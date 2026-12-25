//! Per-user desktop login startup registration.

use anyhow::{Context as _, Result};

mod format;

pub(super) use format::LoginEntry;

fn executable() -> Result<String> {
    std::env::current_exe()
        .context("could not locate the ShareR executable")?
        .into_os_string()
        .into_string()
        .map_err(|path| {
            anyhow::anyhow!(
                "ShareR's executable path is not valid Unicode: {}",
                path.display()
            )
        })
}

pub(super) fn set_enabled(enabled: bool) -> Result<()> {
    set_registration(enabled).context(if enabled {
        "could not enable login startup"
    } else {
        "could not disable login startup"
    })
}

#[cfg(windows)]
fn set_registration(enabled: bool) -> Result<()> {
    if !enabled {
        return set_windows_registration(windows_registry::CURRENT_USER, false, "");
    }

    let command = format::windows_command(&executable()?)?;

    set_windows_registration(windows_registry::CURRENT_USER, enabled, &command)
}

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const APPROVAL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

#[cfg(windows)]
fn registry_optional<T>(value: windows_registry::Result<T>) -> Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),

        Err(error)
            if error.code().0 == 0x8007_0002_u32.cast_signed()
                || error.code().0 == 0x8007_0003_u32.cast_signed() =>
        {
            Ok(None)
        }

        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn set_windows_registration(
    root: &windows_registry::Key,
    enabled: bool,
    command: &str,
) -> Result<()> {
    if !enabled {
        if let Some(run) = registry_optional(root.options().write().open(RUN_KEY))? {
            registry_optional(run.remove_value("ShareR"))?;
        }

        return Ok(());
    }

    let run = root.create(RUN_KEY)?;
    let approval = root.create(APPROVAL_KEY)?;
    let previous = registry_optional(run.get_value("ShareR"))?;

    run.set_string("ShareR", command)?;

    if let Err(error) = approval.set_bytes(
        "ShareR",
        windows_registry::Type::Bytes,
        &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ) {
        let restored = match previous {
            Some(value) => run.set_value("ShareR", &value),
            None => run.remove_value("ShareR"),
        };

        restored.context("login startup failed and its previous command could not be restored")?;

        return Err(error).context("could not enable the startup entry in Windows");
    }

    Ok(())
}

#[cfg(windows)]
fn windows_login_entry(root: &windows_registry::Key, executable: &str) -> Result<LoginEntry> {
    let Some(run) = registry_optional(root.open(RUN_KEY))? else {
        return Ok(LoginEntry::Nothing);
    };
    let Some(command) = registry_optional(run.get_string("ShareR"))? else {
        return Ok(LoginEntry::Nothing);
    };
    let is_approved = match registry_optional(root.open(APPROVAL_KEY))? {
        Some(approval) => registry_optional(approval.get_value("ShareR"))?.is_none_or(|value| {
            value.ty() == windows_registry::Type::Bytes && format::windows_startup_approved(&value)
        }),

        None => true,
    };

    if is_approved {
        format::windows_entry(&command, executable)
    } else {
        Ok(LoginEntry::Nothing)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn registration_path() -> Result<std::path::PathBuf> {
    let home = directories::BaseDirs::new().context("could not find the home directory")?;

    #[cfg(target_os = "linux")]
    {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.home_dir().join(".config"));

        Ok(config.join("autostart").join("ShareR.desktop"))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(home.home_dir().join("Library/LaunchAgents/ShareR.plist"))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn set_registration(enabled: bool) -> Result<()> {
    use std::io::Write as _;

    let path = registration_path()?;

    if !enabled {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        };
    }

    let executable = executable()?;
    #[cfg(target_os = "linux")]
    let data = format::linux_desktop_entry(&executable)?;
    #[cfg(target_os = "macos")]
    let data = format::launch_agent(&executable)?;
    let directory = path
        .parent()
        .context("login startup directory is missing")?;

    cap_std::fs::Dir::create_ambient_dir_all(directory, cap_std::ambient_authority())
        .context("could not create the login startup directory")?;
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .context("could not create a temporary login startup entry")?;

    file.write_all(data.as_bytes())
        .context("could not write the login startup entry")?;
    file.persist(path)
        .context("could not replace the login startup entry")?;

    Ok(())
}

/// What starts at login. Another copy only counts as long as its program is there.
pub(super) fn login_entry() -> Result<LoginEntry> {
    let entry = registered(&executable()?).context("could not inspect login startup")?;

    Ok(match entry {
        LoginEntry::OtherCopy(program) if !program.is_file() => LoginEntry::Nothing,
        entry => entry,
    })
}

#[cfg(windows)]
fn registered(executable: &str) -> Result<LoginEntry> {
    windows_login_entry(windows_registry::CURRENT_USER, executable)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn registered(executable: &str) -> Result<LoginEntry> {
    let data = match std::fs::read_to_string(registration_path()?) {
        Ok(data) => data,

        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LoginEntry::Nothing);
        }

        Err(error) => return Err(error.into()),
    };

    #[cfg(target_os = "linux")]
    return format::linux_entry(&data, executable);

    #[cfg(target_os = "macos")]
    return Ok(format::launch_agent_entry(&data, executable));
}

#[cfg(all(test, windows))]
mod tests {
    use super::{
        APPROVAL_KEY, LoginEntry, RUN_KEY, format, set_windows_registration, windows_login_entry,
    };

    struct TestKey(String);

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = windows_registry::CURRENT_USER.remove_tree(&self.0);
        }
    }

    #[test]
    fn per_user_registration_tracks_command_and_windows_disable_state() {
        let directory = tempfile::tempdir().unwrap();
        let test_key = TestKey(format!(
            "Software\\ShareR.Tests\\{}",
            directory.path().file_name().unwrap().to_string_lossy()
        ));
        let root = windows_registry::CURRENT_USER.create(&test_key.0).unwrap();
        let executable = r"C:\Program Files\ShareR\ShareR.exe";
        let command = &format::windows_command(executable).unwrap();
        let entry = |executable| windows_login_entry(&root, executable).unwrap();

        assert_eq!(entry(executable), LoginEntry::Nothing);
        set_windows_registration(&root, true, command).unwrap();
        assert_eq!(entry(executable), LoginEntry::ThisCopy);
        assert_eq!(
            entry(r"D:\ShareR\ShareR.exe"),
            LoginEntry::OtherCopy(executable.into())
        );
        let approval = root.create(APPROVAL_KEY).unwrap();

        approval
            .set_bytes(
                "ShareR",
                windows_registry::Type::Bytes,
                &[3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            )
            .unwrap();
        assert_eq!(entry(executable), LoginEntry::Nothing);
        assert_eq!(entry(r"D:\ShareR\ShareR.exe"), LoginEntry::Nothing);
        set_windows_registration(&root, true, command).unwrap();
        assert_eq!(entry(executable), LoginEntry::ThisCopy);
        root.create(RUN_KEY)
            .unwrap()
            .set_string("OtherApp", "untouched")
            .unwrap();
        set_windows_registration(&root, false, command).unwrap();
        assert_eq!(entry(executable), LoginEntry::Nothing);
        assert_eq!(
            root.open(RUN_KEY).unwrap().get_string("OtherApp").unwrap(),
            "untouched"
        );
        drop(approval);
        drop(root);
    }
}
