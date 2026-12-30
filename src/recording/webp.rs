//! Record an animated WebP file, frame by frame.
//!
//! A frame that is the same as the last one only makes that one longer.
//! Of any other frame, only the part that changed is encoded, by several threads at once.

use std::{
    collections::VecDeque,
    io::{Seek, Write},
    sync::Arc,
    thread::{self, JoinHandle},
};

use anyhow::{Context as _, Result};
use sharer::capture::recording_frame_bytes;

use super::{Added, Ending, Finished, FrameWriter, UNEXPECTED_FRAME_SIZE};
use changes::Area;
use container::Container;

mod changes;
mod container;
mod encoder;

pub(super) use container::{HEADER_BYTES, repair};

/// Each thread holds a frame of up to 32 MiB. More of them only help to record 4K at 60 fps.
const MOST_THREADS: usize = 4;

/// The pixels of a frame, which the next one is compared with.
struct Frame(Vec<u8>);

/// A frame whose turn in the file has not come.
struct Pending {
    area: Area,
    timestamp: i32,
    encoder: JoinHandle<Result<Vec<u8>>>,
}

pub(super) struct WebpWriter<W> {
    file: Container<W>,
    latest: Option<Arc<Frame>>,
    pending: VecDeque<Pending>,
    threads: usize,
    /// The time of the first frame that is missing. The file was full, or something failed.
    end: Option<i32>,
}

impl<W> WebpWriter<W>
where
    W: Write + Seek,
{
    pub(super) fn new(output: W, dimensions: (u32, u32), max_bytes: u64) -> Result<Self> {
        let processors = thread::available_parallelism().map_or(1, usize::from);

        Ok(Self {
            file: Container::new(output, dimensions, max_bytes)?,
            latest: None,
            pending: VecDeque::new(),
            // The other half is for what is being recorded.
            threads: (processors / 2).clamp(1, MOST_THREADS),
            end: None,
        })
    }

    /// Write the frames that are ready, and wait until at most `most` are left.
    ///
    /// Returns false if the file is full. Nothing is written after that, or after a failure.
    fn write_until(&mut self, most: usize) -> Result<bool> {
        while self.pending.len() > most
            || self
                .pending
                .front()
                .is_some_and(|next| next.encoder.is_finished())
        {
            let Some(next) = self.pending.pop_front() else {
                break;
            };
            let written = next
                .encoder
                .join()
                .map_err(|error| {
                    anyhow::anyhow!("the WebP encoder stopped unexpectedly: {error:?}")
                })
                .flatten()
                .and_then(|encoded| self.file.add_frame(&encoded, next.area, next.timestamp));

            if !matches!(written, Ok(true)) {
                self.end = Some(next.timestamp);
                self.pending.clear();

                return written;
            }
        }

        Ok(true)
    }
}

impl<W> FrameWriter for WebpWriter<W>
where
    W: Write + Seek,
{
    type Output = W;

    fn dimensions(&self) -> (u32, u32) {
        self.file.dimensions()
    }

    fn add_rgba(&mut self, image: Option<Vec<u8>>, timestamp: i32) -> Result<Added> {
        let dimensions = self.dimensions();

        if let Some(image) = &image {
            anyhow::ensure!(
                image.len() == recording_frame_bytes(dimensions)?,
                UNEXPECTED_FRAME_SIZE
            );
        }

        let changed = match (&image, &self.latest) {
            (None, _) => None,
            (Some(image), Some(latest)) => changes::between(&latest.0, image, dimensions),
            (Some(_), None) => Some(Area::whole(dimensions)),
        };
        let (Some(image), Some(area)) = (image, changed) else {
            // A frame stays until the next one, and says how long that was only then.
            let is_open = self.write_until(self.threads)?;

            return Ok(if is_open { Added::Kept } else { Added::Full });
        };

        // Waiting here slows the recording down instead of filling the memory.
        if !self.write_until(self.threads - 1)? {
            return Ok(Added::Full);
        }

        let width = usize::try_from(dimensions.0)?;
        let frame = Arc::new(Frame(image));

        self.latest = Some(Arc::clone(&frame));
        self.pending.push_back(Pending {
            area,
            timestamp,
            encoder: thread::Builder::new()
                .name("sharer-webp".into())
                .spawn(move || encoder::encode(&frame.0, width, area))
                .context("failed to start the WebP encoder")?,
        });

        Ok(Added::Kept)
    }

    fn finish(mut self, timestamp: i32) -> Result<Finished<W>> {
        let ending = match self.write_until(0) {
            Ok(true) => Ending::Requested,
            Ok(false) => Ending::FileLimit,
            Err(error) if self.file.is_empty() => return Err(error),
            Err(error) => Ending::Failed(error),
        };
        let (output, length) = self.file.finish(self.end.unwrap_or(timestamp))?;

        Ok(Finished {
            output,
            length,
            ending,
        })
    }
}

#[cfg(test)]
mod tests;
