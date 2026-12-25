//! The commands that do what a shortcut does, for the keyboard settings of the desktop.

use clap::ValueEnum as _;

use super::{
    desktop::Desktop,
    state::{NoticeArea, ShortcutSlot},
};

impl Desktop {
    /// Something to try an own server with. It holds no value of the user.
    pub(crate) fn copy_example(&mut self, example: &str) {
        self.copy_text(NoticeArea::Application, "Example", example);
    }

    pub(crate) fn copy_command(&mut self, slot: ShortcutSlot) {
        self.copy_text(NoticeArea::Application, "Command", &command(slot));
    }
}

/// A command as a shell reads it, with the whole path of this program.
///
/// Desktops often know fewer folders with programs than a terminal does.
pub(crate) fn command(slot: ShortcutSlot) -> String {
    let program = std::env::current_exe()
        .ok()
        .and_then(|program| program.into_os_string().into_string().ok())
        .unwrap_or_else(|| "ShareR".to_owned());
    let action = slot.task().to_possible_value();
    let action = action.as_ref().map_or("", |action| action.get_name());

    format!("{} --start {action}", quoted(&program))
}

/// Protect a path from the shell, but only if the shell would change it.
fn quoted(path: &str) -> String {
    let is_plain = path
        .chars()
        .all(|letter| letter.is_alphanumeric() || "/._-+@%:,".contains(letter));

    if is_plain {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;
    use crate::cli::Cli;

    #[test]
    fn a_shell_sees_the_path_of_the_program_as_one_word() {
        assert_eq!(quoted("/usr/bin/ShareR"), "/usr/bin/ShareR");
        assert_eq!(quoted("/opt/Share R/bin"), "'/opt/Share R/bin'");
        assert_eq!(quoted("/opt/it's"), r"'/opt/it'\''s'");
        assert_eq!(quoted("/opt/$HOME"), "'/opt/$HOME'");
    }

    #[test]
    fn every_command_is_understood() {
        for slot in ShortcutSlot::ALL {
            let command = command(slot);
            let (_, arguments) = command.split_once(" --start ").unwrap();
            let cli = Cli::try_parse_from(["ShareR", "--start", arguments]).unwrap();

            assert_eq!(cli.start, Some(slot.task()));
        }
    }
}
