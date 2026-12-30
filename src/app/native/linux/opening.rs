//! Handing links, files, and folders to other programs.

use std::{
    ffi::OsStr,
    io::{Error, Result},
    process::{Command, Stdio},
};

use super::{SOFTWARE_ENVIRONMENT, draws_in_software};

/// Open `target` with the program that the desktop has chosen for it.
///
/// A program that is started here inherits the environment.
/// It must not draw in software only because this one does.
pub(in crate::app) fn open_with_default_program(target: &OsStr) -> Result<()> {
    if !draws_in_software() {
        return open::that(target);
    }

    let mut launchers = open::commands(target);

    launchers.iter_mut().for_each(without_software_rendering);

    use_first(launchers)
}

fn without_software_rendering(command: &mut Command) {
    for name in SOFTWARE_ENVIRONMENT {
        command.env_remove(name);
    }
}

/// Run one launcher after the other until one of them succeeds.
///
/// The first error of a launcher that is installed says the most.
fn use_first(launchers: Vec<Command>) -> Result<()> {
    let mut failure = None;
    let mut absence = Error::other("there is no launcher");

    for mut launcher in launchers {
        launcher
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        match launcher.status() {
            Ok(status) if status.success() => return Ok(()),

            Ok(status) => {
                failure.get_or_insert_with(|| Error::other(status.to_string()));
            }

            Err(error) => absence = error,
        }
    }

    Err(failure.unwrap_or(absence))
}

#[cfg(test)]
mod tests {
    use std::iter;

    use super::{super::software_rendering_command, *};

    #[test]
    fn a_program_that_is_opened_chooses_its_own_driver() {
        let mut command = software_rendering_command(iter::empty()).unwrap();

        assert!(command.get_envs().any(|(_, value)| value.is_some()));

        without_software_rendering(&mut command);

        // Everything that is set for this program has to be taken back.
        let kept = command
            .get_envs()
            .filter(|(_, value)| value.is_some())
            .collect::<Vec<_>>();

        assert_eq!(kept, []);
    }

    #[test]
    fn the_first_launcher_that_works_is_enough() {
        let folder = tempfile::tempdir().unwrap();
        let mark = folder.path().join("again");
        let mut second = Command::new("touch");

        second.arg(&mark);

        use_first(vec![
            Command::new("/nonexistent/launcher"),
            Command::new("false"),
            Command::new("true"),
            second,
        ])
        .unwrap();

        assert!(!mark.exists());
    }

    #[test]
    fn plasma_6_has_a_launcher_as_well() {
        let launchers = open::commands("https://files.example/a");

        assert!(
            launchers
                .iter()
                .any(|launcher| launcher.get_program() == "kde-open6")
        );
    }

    #[test]
    fn a_launcher_that_fails_says_more_than_one_that_is_missing() {
        let error = use_first(vec![
            Command::new("false"),
            Command::new("/nonexistent/launcher"),
        ])
        .unwrap_err();

        assert_eq!(error.to_string(), "exit status: 1");
        assert!(use_first(Vec::new()).is_err());
    }
}
