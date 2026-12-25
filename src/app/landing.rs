//! A capture on its way from the screen to the bench.
//!
//! The file of a capture is written, read, and decoded after the window has come back.
//! Until then the window shows the pixels that were captured, from where they were.

use gpui_kit::{Bounds, DevicePixels, point, size};
use image::RgbaImage;
use num_traits::ToPrimitive as _;
use sharer::{capture::DesktopRegion, upload::UploadPayload};

use super::{
    desktop::Desktop,
    picture_file::{self, Contents, Picture},
    preview,
    state::Preview,
};

/// The pixels of a chosen region, for as long as their file cannot be shown.
#[derive(Debug)]
pub(crate) struct Landing {
    /// Another one for every choice. The bench knows the capture by it.
    serial: u64,
    picture: Option<Picture>,
    /// Whether the file will have as many pixels as the picture says.
    is_exact: bool,
    /// Where the region was, in physical pixels from the corner of the window content.
    origin: Option<Bounds<DevicePixels>>,
    has_arrived: bool,
}

impl Landing {
    /// Stands for the capture on the bench, from the choice on.
    pub(crate) const fn serial(&self) -> u64 {
        self.serial
    }

    pub(crate) const fn picture(&self) -> Option<&Picture> {
        self.picture.as_ref()
    }

    /// Whether the size of the picture is the size of the file.
    pub(crate) const fn is_exact(&self) -> bool {
        self.is_exact
    }

    /// Where the picture has to come from. The file may be there before somebody can see it.
    pub(crate) const fn origin(&self) -> Option<Bounds<DevicePixels>> {
        self.origin
    }

    /// Whether the capture is already the latest result.
    pub(crate) const fn has_arrived(&self) -> bool {
        self.has_arrived
    }
}

/// The pixels of a region that was just chosen.
#[derive(Debug)]
pub(super) struct Cut {
    pub picture: Picture,
    /// Unknown where windows do not learn their place.
    pub origin: Option<Bounds<DevicePixels>>,
}

impl Cut {
    /// The picture of a whole display, whose file is not written yet.
    ///
    /// Reading it takes a moment and belongs on a background thread.
    pub(super) fn whole(payload: &UploadPayload) -> Option<Self> {
        let contents = picture_file::decode(payload.image()?, preview::BOUNDS).ok()?;
        let Contents::Picture(picture) = contents else {
            return None;
        };

        Some(Self {
            picture,
            origin: None,
        })
    }

    /// Prepare the pixels of `region` for the bench. This belongs on a background thread.
    ///
    /// `window` is where the content of the window begins on the desktop.
    pub(super) fn new(
        pixels: &RgbaImage,
        region: DesktopRegion,
        window: Option<(i32, i32)>,
    ) -> Self {
        Self {
            picture: Picture::from_pixels(pixels, preview::BOUNDS),
            origin: window.map(|corner| seen_from(corner, region)),
        }
    }
}

fn seen_from((left, top): (i32, i32), region: DesktopRegion) -> Bounds<DevicePixels> {
    let length = |length: u32| DevicePixels(length.to_i32().unwrap_or(i32::MAX));

    Bounds::new(
        point(
            DevicePixels(region.x().saturating_sub(left)),
            DevicePixels(region.y().saturating_sub(top)),
        ),
        size(length(region.width()), length(region.height())),
    )
}

impl Desktop {
    /// Something was captured, and the window will come back before its file is there.
    pub(super) fn expect_landing(&mut self, Cut { picture, origin }: Cut) {
        self.give_up_landing();
        self.landings = self.landings.wrapping_add(1);
        self.state.landing = Some(Landing {
            serial: self.landings,
            picture: Some(picture),
            is_exact: true,
            origin,
            has_arrived: false,
        });
    }

    /// The region that was chosen last is recorded, in frames of this size.
    ///
    /// Where nobody knows it in advance, the picture has the size of the region on the screen.
    pub(super) const fn measure_landing(&mut self, size: Option<(u32, u32)>) {
        let Some(landing) = &mut self.state.landing else {
            return;
        };

        match (size, &mut landing.picture) {
            (Some(size), Some(picture)) => picture.natural = size,
            (Some(_), None) => {}
            (None, _) => landing.is_exact = false,
        }
    }

    /// The capture failed. What was chosen is not on this computer.
    pub(super) fn abandon_landing(&mut self) {
        if !self.has_landed() {
            self.give_up_landing();
        }
    }

    /// The latest result is over. A region whose file is still on its way stays.
    pub(super) fn forget_landing(&mut self) {
        if self.has_landed() {
            self.give_up_landing();
        }
    }

    /// The latest result has changed. `landing` stays if it became this result.
    ///
    /// That happens as soon as its file is saved, and once more when the upload has ended.
    pub(super) fn settle_landing(&mut self, landing: Option<Landing>, is_same_file: bool) {
        let Some(landing) = landing else {
            return;
        };

        if landing.has_arrived && !is_same_file {
            self.retire(landing.picture);
        } else {
            self.state.landing = Some(Landing {
                has_arrived: true,
                ..landing
            });
        }
    }

    /// Release the chosen pixels as soon as the file itself has its say.
    ///
    /// They stay if the file cannot be shown, because nothing else tells what is in it.
    pub(super) fn relieve_landing(&mut self) {
        if let Some(landing) = &mut self.state.landing
            && landing.has_arrived
            && match self.state.latest.preview {
                Preview::Empty | Preview::Loading => false,
                Preview::Ready(_) => true,
                Preview::Unsupported(_) | Preview::Unavailable(_) => !landing.is_exact,
            }
        {
            let picture = landing.picture.take();

            self.retire(picture);
        }
    }

    /// The window comes back on another page, where nobody sees the picture arrive.
    pub(super) const fn receive_landing_elsewhere(&mut self) {
        if let Some(landing) = &mut self.state.landing {
            landing.origin = None;
        }
    }

    /// Something else is about to lie on the bench. The result before it does not fly again.
    pub(super) fn forget_origin_of_landing(&mut self) {
        if self.has_landed() {
            self.receive_landing_elsewhere();
        }
    }

    pub(super) fn give_up_landing(&mut self) {
        let picture = self
            .state
            .landing
            .take()
            .and_then(|landing| landing.picture);

        self.retire(picture);
    }

    /// Whether the region that was chosen last has become the latest result.
    fn has_landed(&self) -> bool {
        self.state
            .landing
            .as_ref()
            .is_some_and(Landing::has_arrived)
    }
}

#[cfg(test)]
mod tests;
