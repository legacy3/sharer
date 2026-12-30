//! Colors of pictures, for places that take every number for sRGB.

use std::sync::Arc;

use image::RgbaImage;
use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor, TransformOptions};

/// How many bytes are converted at a time.
const PART_BYTES: usize = 64 * 1024;

/// Convert `image` to sRGB from the color profile that its file has.
///
/// The region tool of macOS saves the numbers of the display, and many photos have a wide gamut.
/// Without a profile that describes RGB, the numbers stay as they are.
pub fn to_srgb(image: &mut RgbaImage, profile: Option<&[u8]>) {
    let Some(transform) = profile.and_then(transform_from) else {
        return;
    };
    let mut converted = vec![0; PART_BYTES];

    for pixels in image.chunks_mut(PART_BYTES) {
        let converted = &mut converted[..pixels.len()];

        if transform.transform(pixels, converted).is_ok() {
            pixels.copy_from_slice(converted);
        }
    }
}

fn transform_from(profile: &[u8]) -> Option<Arc<Transform8BitExecutor>> {
    let profile = ColorProfile::new_from_slice(profile).ok()?;

    if profile.color_space != DataColorSpace::Rgb {
        return None;
    }

    profile
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red, green, and a see-through orange of sRGB in the numbers of Display P3.
    const DISPLAY_P3: [u8; 12] = [234, 51, 35, 255, 117, 251, 76, 255, 189, 124, 58, 128];
    const SRGB: [u8; 12] = [255, 0, 0, 255, 0, 255, 0, 255, 200, 120, 40, 128];

    fn converted(profile: Option<&[u8]>) -> Vec<u8> {
        let mut image = RgbaImage::from_raw(3, 1, DISPLAY_P3.to_vec()).unwrap();

        to_srgb(&mut image, profile);

        image.into_raw()
    }

    #[test]
    fn the_numbers_of_a_display_become_srgb() {
        let profile = ColorProfile::new_display_p3().encode().unwrap();

        for (converted, expected) in converted(Some(&profile)).into_iter().zip(SRGB) {
            assert!(converted.abs_diff(expected) <= 3, "{converted}, {expected}");
        }
    }

    #[test]
    fn a_picture_without_a_useful_profile_stays_as_it_is() {
        let gray = ColorProfile::new_gray_with_gamma(2.2).encode().unwrap();

        for profile in [None, Some(b"damaged".as_slice()), Some(&gray)] {
            assert_eq!(converted(profile), DISPLAY_P3);
        }
    }

    #[test]
    fn srgb_with_a_profile_stays_as_it_is() {
        let profile = ColorProfile::new_srgb().encode().unwrap();

        for (converted, expected) in converted(Some(&profile)).into_iter().zip(DISPLAY_P3) {
            assert!(converted.abs_diff(expected) <= 1, "{converted}, {expected}");
        }
    }
}
