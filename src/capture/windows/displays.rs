//! Which displays show HDR, and how bright white is on them.

use anyhow::{Context as _, Result};
use windows::{
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
            DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
            DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
            GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
        },
        Foundation::LUID,
        Graphics::Dxgi::{
            Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, CreateDXGIFactory1, IDXGIAdapter1,
            IDXGIFactory1, IDXGIOutput6,
        },
    },
    core::Interface as _,
};

use crate::capture::scrgb::Range;

/// A display that shows HDR.
#[derive(Debug)]
pub(super) struct HighRange {
    /// The name that Windows gives the display.
    pub(super) device: String,
    /// How bright white and the brightest light are on it.
    pub(super) range: Range,
}

/// The displays that show HDR right now.
///
/// Advanced Color alone does not mean HDR. It also manages the colors of ordinary displays.
/// There, 1.0 is the white of the display and not a number of nits.
/// Only DXGI knows the difference, and asking it can wake a graphics chip that sleeps.
pub(super) fn high_range() -> Vec<HighRange> {
    let paths = active_paths();

    if let Ok(paths) = &paths
        && !paths.iter().any(has_advanced_color)
    {
        return Vec::new();
    }

    let paths = paths.unwrap_or_default();

    hdr_outputs()
        .into_iter()
        .map(|(device, brightest_nits)| {
            let level = paths
                .iter()
                .filter(|path| source_name(path).as_ref() == Some(&device))
                .find_map(white_level);

            HighRange {
                device,
                range: Range::reported(level, brightest_nits),
            }
        })
        .collect()
}

#[expect(unsafe_code, reason = "Windows fills buffers of the caller")]
fn active_paths() -> Result<Vec<DISPLAYCONFIG_PATH_INFO>> {
    let (mut path_count, mut mode_count) = (0, 0);

    // SAFETY: Windows only writes the two counts.
    unsafe {
        GetDisplayConfigBufferSizes(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut path_count,
            &raw mut mode_count,
        )
    }
    .ok()
    .context("Windows did not count the displays")?;

    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];

    // SAFETY: Both buffers have the lengths that are passed with them.
    unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut path_count,
            paths.as_mut_ptr(),
            &raw mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    }
    .ok()
    .context("Windows did not list the displays")?;
    paths.truncate(path_count as usize);

    Ok(paths)
}

/// What a query about a display begins with. `T` is the structure of its answer.
fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        // Windows answers with an error if this does not fit.
        size: u32::try_from(size_of::<T>()).unwrap_or_default(),
        adapterId: adapter,
        id,
    }
}

#[expect(unsafe_code, reason = "Windows fills a structure of the caller")]
fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut answer = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            path.sourceInfo.adapterId,
            path.sourceInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: The header names the kind and the size of the structure that it begins.
    let status = unsafe { DisplayConfigGetDeviceInfo(&raw mut answer.header) };

    (status == 0).then(|| text(&answer.viewGdiDeviceName))
}

#[expect(unsafe_code, reason = "Windows fills a structure of the caller")]
fn has_advanced_color(path: &DISPLAYCONFIG_PATH_INFO) -> bool {
    const ENABLED: u32 = 0b10;

    let mut answer = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            path.targetInfo.adapterId,
            path.targetInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: The header names the kind and the size of the structure that it begins.
    let status = unsafe { DisplayConfigGetDeviceInfo(&raw mut answer.header) };
    // SAFETY: Both fields of the union are plain numbers of the same size.
    let flags = unsafe { answer.Anonymous.value };

    status == 0 && flags & ENABLED != 0
}

#[expect(unsafe_code, reason = "Windows fills a structure of the caller")]
fn white_level(path: &DISPLAYCONFIG_PATH_INFO) -> Option<u32> {
    let mut answer = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            path.targetInfo.adapterId,
            path.targetInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: The header names the kind and the size of the structure that it begins.
    let status = unsafe { DisplayConfigGetDeviceInfo(&raw mut answer.header) };

    (status == 0).then_some(answer.SDRWhiteLevel)
}

/// The displays that DXGI drives with HDR, and how many nits they reach.
#[expect(unsafe_code, reason = "DXGI is a COM interface")]
fn hdr_outputs() -> Vec<(String, f32)> {
    // SAFETY: The call takes nothing and returns an object that counts its owners.
    // The object is new each time, because an old one does not notice other settings.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };

    (0..)
        // SAFETY: Any number is allowed. The first one without an adapter is an error.
        .map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok())
        .flat_map(|adapter| hdr_outputs_of(&adapter))
        .collect()
}

#[expect(unsafe_code, reason = "DXGI is a COM interface")]
fn hdr_outputs_of(adapter: &IDXGIAdapter1) -> Vec<(String, f32)> {
    (0..)
        // SAFETY: Any number is allowed. The first one without a display is an error.
        .map_while(|index| unsafe { adapter.EnumOutputs(index) }.ok())
        .filter_map(|output| output.cast::<IDXGIOutput6>().ok())
        // SAFETY: The call only returns a description by value.
        .filter_map(|output| unsafe { output.GetDesc1() }.ok())
        .filter(|output| output.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
        .map(|output| (text(&output.DeviceName), output.MaxLuminance))
        .collect()
}

fn text(wide: &[u16]) -> String {
    let end = wide
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(wide.len());

    String::from_utf16_lossy(&wide[..end])
}

#[cfg(test)]
mod tests;
