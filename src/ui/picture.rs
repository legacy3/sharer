//! Pixels on their way to the graphics card.

use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

/// Turn decoded pixels into something a window can draw, without copying them.
pub(crate) fn render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // The renderer expects blue first.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }

    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn colors_are_reordered_in_place() {
        let mut pixels = RgbaImage::new(2, 1);

        pixels.put_pixel(0, 0, Rgba([1, 2, 3, 4]));
        pixels.put_pixel(1, 0, Rgba([5, 6, 7, 8]));

        assert_eq!(
            render_image(pixels).as_bytes(0),
            Some([3, 2, 1, 4, 7, 6, 5, 8].as_slice())
        );
    }
}
