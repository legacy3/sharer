//! The colors in a picture that an X server hands over.

use image::RgbaImage;
use num_traits::ToPrimitive as _;
use x11rb::protocol::xproto::{ImageOrder, Screen, Setup, VisualClass};

/// How an X server stores the pixels of a screen.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pixels {
    layout: Layout,
    order: ImageOrder,
}

#[derive(Clone, Copy, Debug)]
enum Layout {
    /// Four bytes: one for each color, and one that says nothing. Nearly every screen has it.
    Bytes,
    /// Four bytes with ten bits for each color. The masks say which bits are red, green, and blue.
    Wide([u32; 3]),
    /// Two bytes with five or six bits for each color.
    Narrow {
        masks: [u32; 3],
        /// The length of every line is a multiple of so many bytes.
        padding: usize,
    },
}

impl Pixels {
    /// Nothing for a screen that stores them in another way, for example with a palette.
    pub(super) fn of(setup: &Setup, screen: &Screen) -> Option<Self> {
        let depth = screen.root_depth;
        let format = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == depth)?;
        let layout = match (depth, format.bits_per_pixel) {
            (24 | 32, 32) => Layout::Bytes,

            (30, 32) => Layout::Wide(masks(screen, [10, 10, 10])?),

            (15 | 16, 16) => Layout::Narrow {
                masks: masks(screen, [5, 5, 5]).or_else(|| masks(screen, [5, 6, 5]))?,
                padding: usize::from(format.scanline_pad / 8).max(1),
            },

            _ => return None,
        };

        Some(Self {
            layout,
            order: setup.image_byte_order,
        })
    }

    /// Make a picture of what the X server sent.
    pub(super) fn picture(self, mut data: Vec<u8>, width: u32, height: u32) -> Option<RgbaImage> {
        let is_lowest_first = self.order == ImageOrder::LSB_FIRST;

        match self.layout {
            Layout::Bytes => {
                for pixel in data.as_chunks_mut::<4>().0 {
                    if is_lowest_first {
                        pixel.swap(0, 2);
                    } else {
                        pixel.rotate_left(1);
                    }

                    pixel[3] = u8::MAX;
                }
            }

            Layout::Wide(masks) => {
                for pixel in data.as_chunks_mut::<4>().0 {
                    let bits = if is_lowest_first {
                        u32::from_le_bytes(*pixel)
                    } else {
                        u32::from_be_bytes(*pixel)
                    };

                    *pixel = color(bits, masks);
                }
            }

            Layout::Narrow { masks, padding } => {
                let (width, height) = (width.to_usize()?, height.to_usize()?);
                let line = width * 2;
                let mut pixels = Vec::with_capacity(width * height * 4);

                for padded in data
                    .chunks_exact(line.next_multiple_of(padding))
                    .take(height)
                {
                    for pixel in padded[..line].as_chunks::<2>().0 {
                        let bits = if is_lowest_first {
                            u16::from_le_bytes(*pixel)
                        } else {
                            u16::from_be_bytes(*pixel)
                        };

                        pixels.extend(color(bits.into(), masks));
                    }
                }

                data = pixels;
            }
        }

        RgbaImage::from_raw(width, height, data)
    }
}

/// The bits of red, green, and blue, if each has so many in one piece.
fn masks(screen: &Screen, lengths: [u32; 3]) -> Option<[u32; 3]> {
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| &depth.visuals)
        .find(|visual| visual.visual_id == screen.root_visual)?;
    let masks = [visual.red_mask, visual.green_mask, visual.blue_mask];
    let is_known = masks.into_iter().zip(lengths).all(|(mask, length)| {
        mask.count_ones() == length
            && mask.leading_zeros() + length + mask.trailing_zeros() == u32::BITS
    });

    (visual.class == VisualClass::TRUE_COLOR && is_known).then_some(masks)
}

/// Bring every color of a pixel to eight bits. The desktop has nothing behind it.
fn color(pixel: u32, masks: [u32; 3]) -> [u8; 4] {
    let [red, green, blue] = masks.map(|mask| {
        let length = mask.count_ones();
        let part = (pixel & mask) >> mask.trailing_zeros();
        let part = if length > 8 {
            part >> (length - 8)
        } else {
            // The highest bits fill the gap at the end, so that white stays white.
            (part << (8 - length)) | (part >> (2 * length - 8))
        };

        part.to_le_bytes()[0]
    });

    [red, green, blue, u8::MAX]
}

#[cfg(test)]
mod tests {
    use x11rb::protocol::xproto::{Depth, Format, Visualtype};

    use super::*;

    const RGB888: [u32; 3] = [0x00ff_0000, 0x0000_ff00, 0x0000_00ff];
    const RGB101010: [u32; 3] = [0x3ff0_0000, 0x000f_fc00, 0x0000_03ff];
    const BGR101010: [u32; 3] = [0x0000_03ff, 0x000f_fc00, 0x3ff0_0000];
    const RGB565: [u32; 3] = [0xf800, 0x07e0, 0x001f];
    const RGB555: [u32; 3] = [0x7c00, 0x03e0, 0x001f];

    /// How a server says that it has only this kind of pixels.
    fn server(
        (root_depth, bits_per_pixel): (u8, u8),
        class: VisualClass,
        [red_mask, green_mask, blue_mask]: [u32; 3],
    ) -> (Setup, Screen) {
        const VISUAL: u32 = 33;

        let setup = Setup {
            pixmap_formats: vec![Format {
                depth: root_depth,
                bits_per_pixel,
                scanline_pad: 32,
            }],
            ..Setup::default()
        };
        let visual = Visualtype {
            visual_id: VISUAL,
            class,
            red_mask,
            green_mask,
            blue_mask,
            ..Visualtype::default()
        };
        let screen = Screen {
            root_depth,
            root_visual: VISUAL,
            allowed_depths: vec![Depth {
                depth: root_depth,
                visuals: vec![visual],
            }],
            ..Screen::default()
        };

        (setup, screen)
    }

    #[test]
    fn every_layout_gives_the_same_colors() {
        const COLORS: [[u8; 4]; 5] = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255; 4],
            [0, 0, 0, 255],
        ];

        for (sizes, masks) in [
            ((24, 32), RGB888),
            ((32, 32), RGB888),
            ((30, 32), RGB101010),
            ((30, 32), BGR101010),
            ((16, 16), RGB565),
            ((15, 16), RGB555),
        ] {
            let [red, green, blue] = masks;
            let length = usize::from(sizes.1 / 8);

            for order in [ImageOrder::LSB_FIRST, ImageOrder::MSB_FIRST] {
                let mut line = [red, green, blue, red | green | blue, 0]
                    .into_iter()
                    .flat_map(|pixel| match order {
                        ImageOrder::LSB_FIRST => pixel.to_le_bytes()[..length].to_vec(),
                        _ => pixel.to_be_bytes()[4 - length..].to_vec(),
                    })
                    .collect::<Vec<_>>();

                // Five short pixels leave a gap at the end, and nobody says what is in it.
                line.resize(line.len().next_multiple_of(4), 0xaa);

                let (mut setup, screen) = server(sizes, VisualClass::TRUE_COLOR, masks);

                setup.image_byte_order = order;

                let picture = Pixels::of(&setup, &screen)
                    .and_then(|pixels| pixels.picture(line.repeat(2), 5, 2))
                    .unwrap();

                for row in picture.rows() {
                    assert!(
                        row.map(|pixel| pixel.0).eq(COLORS),
                        "{sizes:?} {masks:x?} {order:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_steps_between_black_and_white_are_even() {
        assert_eq!(color(0x8410, RGB565), [132, 130, 132, 255]);
        assert_eq!(color(0x0821, RGB565), [8, 4, 8, 255]);
        assert_eq!(color(0x0421, RGB555), [8, 8, 8, 255]);

        // Red is in the middle, green right below the next step, and blue right on the first one.
        let pixel = (512 << 20) | (515 << 10) | 4;

        assert_eq!(color(pixel, RGB101010), [128, 128, 1, 255]);
    }

    #[test]
    fn pixels_in_an_unknown_order_are_not_guessed() {
        let is_known = |sizes, class, masks| {
            let (setup, screen) = server(sizes, class, masks);

            Pixels::of(&setup, &screen).is_some()
        };
        let colors = VisualClass::TRUE_COLOR;

        assert!(is_known((30, 32), colors, RGB101010));

        for (sizes, class, masks) in [
            ((8, 8), VisualClass::PSEUDO_COLOR, [0; 3]),
            ((8, 8), colors, [0xe0, 0x1c, 0x03]),
            ((16, 16), VisualClass::DIRECT_COLOR, RGB565),
            ((16, 32), colors, RGB565),
            ((24, 24), colors, RGB888),
            ((30, 32), colors, RGB888),
            ((30, 32), colors, [0x3ff0_0000, 0x000f_fc00, 0x8000_01ff]),
        ] {
            assert!(!is_known(sizes, class, masks), "{sizes:?} {masks:x?}");
        }
    }
}
