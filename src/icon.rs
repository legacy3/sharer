//! The icon in the tray, or in the menu bar of macOS.

use anyhow::{Context as _, Result};
use image::{Pixel as _, Rgba, RgbaImage};
use num_traits::ToPrimitive as _;

/// macOS draws its menu bar in one color, with every icon in it.
///
/// Such a template has black shapes, and the system chooses their color.
const IS_TEMPLATE: bool = cfg!(target_os = "macos");

/// One color, for the menu bar. It has room for 18 points, which are 36 pixels on most Macs.
const TEMPLATE: (&[u8], u32) = (include_bytes!("../assets/macos/menu-bar.png"), 36);
/// Its pixels for each point. Other systems choose the size of an icon themselves.
const TEMPLATE_SCALE: f64 = 2.;
const LOGO: (&[u8], u32) = (include_bytes!("../assets/sharer.png"), 32);

/// The light of a running recording, brighter than the orange logo.
const LIGHT: Rgba<u8> = Rgba([0xF0, 0x2A, 0x2A, 0xFF]);
/// The part of the icon that the light takes. It must be seen in 16 pixels.
const LIGHT_SHARE: f32 = 0.5;
/// The free space around the light, which keeps it apart from the logo.
const GAP_SHARE: f32 = 0.07;

/// What the icon says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Look {
    Idle,
    Recording,
}

fn picture((file, size): (&[u8], u32)) -> Result<RgbaImage> {
    let picture = image::load_from_memory(file)
        .context("embedded logo is not an image")?
        .into_rgba8();

    Ok(if picture.dimensions() == (size, size) {
        picture
    } else {
        image::imageops::resize(&picture, size, size, image::imageops::FilterType::Lanczos3)
    })
}

/// Put a light into the lower right corner.
///
/// In the one color of a template its round shape has to say it alone.
fn light_up(picture: &mut RgbaImage, color: Rgba<u8>) {
    let size = picture.width();
    let whole = size.to_f32().unwrap_or_default();
    let radius = whole * LIGHT_SHARE / 2.;
    let center = whole - radius;
    // How much of a pixel lies within a circle around the center of the light.
    let share = |x: u32, y: u32, radius: f32| {
        let away = |place: u32| place.to_f32().unwrap_or_default() + 0.5 - center;

        (radius - away(x).hypot(away(y)) + 0.5).clamp(0., 1.)
    };

    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let left = 1. - share(x, y, radius + whole * GAP_SHARE);
        let light = share(x, y, radius);
        let faded = |alpha: u8, share: f32| {
            (f32::from(alpha) * share)
                .round()
                .to_u8()
                .unwrap_or_default()
        };
        let [red, green, blue, alpha] = color.0;

        pixel.0[3] = faded(pixel.0[3], left);
        pixel.blend(&Rgba([red, green, blue, faded(alpha, light)]));
    }
}

pub(super) fn tray_icon(look: Look) -> Result<tray_icon::Icon> {
    let mut picture = picture(if IS_TEMPLATE { TEMPLATE } else { LOGO })?;

    if look == Look::Recording {
        let black = Rgba([0, 0, 0, 0xFF]);

        light_up(&mut picture, if IS_TEMPLATE { black } else { LIGHT });
    }

    let (width, height) = picture.dimensions();

    tray_icon::Icon::from_rgba_with_scale(picture.into_raw(), width, height, TEMPLATE_SCALE)
        .context("embedded logo has invalid dimensions")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_one_color(picture: &RgbaImage) -> bool {
        picture
            .pixels()
            .all(|pixel| pixel.0[3] == 0 || pixel.0[..3] == [0; 3])
    }

    #[test]
    fn the_icon_of_the_menu_bar_is_a_template() {
        let mut picture = picture(TEMPLATE).unwrap();

        assert!(is_one_color(&picture));
        assert!(picture.pixels().any(|pixel| pixel.0[3] == 255));
        assert_eq!(picture.get_pixel(0, 0).0[3], 0);

        light_up(&mut picture, Rgba([0, 0, 0, 255]));

        assert!(is_one_color(&picture), "the system chooses the color");
    }

    #[test]
    fn a_recording_has_a_light_that_stands_apart_from_the_logo() {
        let logo = picture(LOGO).unwrap();
        let mut lit = logo.clone();

        light_up(&mut lit, LIGHT);

        assert_eq!(*lit.get_pixel(24, 24), LIGHT);
        assert_eq!(*lit.get_pixel(30, 24), LIGHT);
        assert_eq!(lit.get_pixel(24, 14).0[3], 0, "a gap around the light");
        assert_eq!(lit.get_pixel(8, 8), logo.get_pixel(8, 8));
    }

    #[test]
    fn every_system_gets_its_icons() {
        for look in [Look::Idle, Look::Recording] {
            tray_icon(look).unwrap();
        }
    }
}
