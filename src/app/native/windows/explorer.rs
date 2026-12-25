//! Asking File Explorer to show a file.

use std::path::Path;

use windows::{
    Win32::{
        System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        },
        UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems},
    },
    core::{Error, HSTRING, Result},
};

/// Open the folder of a file, or bring up its window, and select the file.
///
/// Blocks until File Explorer has answered.
/// Commas and quotes in a name would confuse the options of `explorer.exe`, but not this.
#[expect(unsafe_code, reason = "the shell has only these Win32 functions")]
pub(in crate::app) fn select_in_explorer(path: &Path) -> Result<()> {
    // SAFETY: this thread belongs to the caller, and the call is undone below.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;

    // SAFETY: the string ends with a zero, and lives longer than the call.
    let item = unsafe { ILCreateFromPathW(&HSTRING::from(path)) };
    let result = if item.is_null() {
        Err(Error::from_thread())
    } else {
        // SAFETY: the list was made by the shell. Without items it names the one to select.
        let result = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };

        // SAFETY: nothing else has the list, and nothing uses it afterwards.
        unsafe { ILFree(Some(item)) };

        result
    };

    // SAFETY: this ends what `CoInitializeEx` has begun on the same thread.
    unsafe { CoUninitialize() };

    result
}
