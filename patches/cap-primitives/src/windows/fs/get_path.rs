use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// Calculates system path of `file`.
///
/// This function will automatically strip the extended prefix from the
/// resultant path to allow for joining this resultant path with relative
/// components.
pub(crate) fn get_path(file: &fs::File) -> io::Result<PathBuf> {
    // get system path to the handle
    let path = winx::file::get_file_path(file)?;

    Ok(strip_extended_prefix(&path))
}

fn strip_extended_prefix(path: &Path) -> PathBuf {
    // strip extended prefix; otherwise we will error out on any relative
    // components with `out_path`
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    let unc = OsStr::new(r"\\?\UNC\").encode_wide().collect::<Vec<_>>();
    let wide_final = if wide.starts_with(&unc) {
        // Changed for ShareR: a folder on a network drive is `\\server\share` without the prefix.
        // The branch below would leave `UNC\server\share`, which is a relative path.
        wide[6] = '\\' as u16;
        &wide[6..]
    } else if wide.starts_with(&['\\' as u16, '\\' as _, '?' as _, '\\' as _]) {
        &wide[4..]
    } else {
        &wide
    };
    PathBuf::from(OsString::from_wide(wide_final))
}

/// Convenience function for calling `get_path` and concatenating the result
/// with `path`.
pub(super) fn concatenate(file: &fs::File, path: &Path) -> io::Result<PathBuf> {
    let file_path = get_path(file)?;
    Ok(file_path.join(path))
}

// Added for ShareR.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_without_its_prefix_leads_to_the_same_place() {
        for (path, expected) in [
            (r"\\?\UNC\server\share", r"\\server\share\a.png"),
            (r"\\?\UNC\server\share\", r"\\server\share\a.png"),
            (r"\\?\UNC\Mac\Home\Bilder für Ärzte\写真", r"\\Mac\Home\Bilder für Ärzte\写真\a.png"),
            (r"\\server\share\UNC", r"\\server\share\UNC\a.png"),
            (r"\\?\C:\", r"C:\a.png"),
            (r"\\?\C:\UNC\写真", r"C:\UNC\写真\a.png"),
            (r"C:\Users", r"C:\Users\a.png"),
        ] {
            let path = strip_extended_prefix(Path::new(path)).join("a.png");

            assert_eq!(path.as_os_str(), expected);
            assert!(path.is_absolute());
        }
    }

    #[test]
    fn a_name_that_is_no_text_stays_as_it_is() {
        let with = |start: &str| {
            let mut wide = OsStr::new(start).encode_wide().collect::<Vec<_>>();

            wide.extend([0xd800, 'x' as u16]);
            PathBuf::from(OsString::from_wide(&wide))
        };

        assert_eq!(
            strip_extended_prefix(&with(r"\\?\UNC\server\share\")),
            with(r"\\server\share\")
        );
    }
}
