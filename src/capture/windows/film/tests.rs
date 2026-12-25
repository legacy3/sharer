use std::time::Duration;

use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
        ID3D11Texture2D,
    },
    Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
    },
};
use windows_capture::d3d11::create_d3d_device;

use super::Projector;
use crate::capture::CropBounds;

const REGION: CropBounds = CropBounds {
    x: 5,
    y: 3,
    width: 7,
    height: 4,
};

/// A picture of 16 x 9 pixels. Every byte of a pixel says where it is, and whose picture it is.
#[expect(unsafe_code, reason = "Direct3D is a COM interface")]
fn picture(device: &ID3D11Device, format: DXGI_FORMAT, pixel: usize, name: u8) -> ID3D11Texture2D {
    let bytes = (0..9)
        .flat_map(|y| (0..16).map(move |x| y * 16 + x + name))
        .flat_map(|place| vec![place; pixel])
        .collect::<Vec<_>>();
    let description = D3D11_TEXTURE2D_DESC {
        Width: 16,
        Height: 9,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        ..Default::default()
    };
    let start = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: u32::try_from(16 * pixel).unwrap(),
        SysMemSlicePitch: 0,
    };
    let mut texture = None;

    // SAFETY: The bytes have the size that is described, and all of it outlives the call.
    unsafe {
        device.CreateTexture2D(
            &raw const description,
            Some(&raw const start),
            Some(&raw mut texture),
        )
    }
    .unwrap();
    texture.unwrap()
}

/// Everything but the capture itself. A machine without a graphics driver proves nothing.
#[test]
fn a_recording_reads_the_region_of_the_newest_picture_once() {
    for (format, pixel) in [
        (DXGI_FORMAT_B8G8R8A8_UNORM, 4),
        (DXGI_FORMAT_R16G16B16A16_FLOAT, 8),
    ] {
        let Ok((device, context)) = create_d3d_device() else {
            return;
        };
        let (projector, mut reader) =
            Projector::connect(device.clone(), context, REGION, format).unwrap();
        let mut next = || {
            let reel = &reader.reel;
            let is_new = reel.exchange(&mut reader.texture, Duration::ZERO)?;
            let bytes = reader.look(pixel, |lines| {
                lines
                    .bytes
                    .chunks(lines.stride)
                    .flat_map(|line| line[..7 * pixel].to_vec())
                    .collect::<Vec<_>>()
            })?;

            reader.ensure_device()?;
            anyhow::Ok((is_new, bytes))
        };
        let region = |name: u8| {
            (3..7)
                .flat_map(|y| (5..12).map(move |x| y * 16 + x + name))
                .flat_map(|place| vec![place; pixel])
                .collect::<Vec<u8>>()
        };

        assert!(!next().unwrap().0);
        projector.project(&picture(&device, format, pixel, 10));
        assert_eq!(next().unwrap(), (true, region(10)));
        // Nothing has changed, so it is still the same.
        assert_eq!(next().unwrap(), (false, region(10)));

        for name in [20, 30, 40] {
            projector.project(&picture(&device, format, pixel, name));
        }

        assert_eq!(next().unwrap(), (true, region(40)));
        projector.reel.fail("the display was disconnected");
        assert_eq!(
            next().unwrap_err().to_string(),
            "the display was disconnected"
        );
    }
}
