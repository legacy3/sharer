//! Serialization for the three login startup formats used by `ShareR`.

use std::path::PathBuf;

use anyhow::Result;

/// What the system starts as `ShareR` at login.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum LoginEntry {
    /// Nothing, or something that only looks like `ShareR`.
    Nothing,
    /// The program that asks.
    ThisCopy,
    /// The program of another copy, which is there after an update to another folder.
    OtherCopy(PathBuf),
}

impl LoginEntry {
    /// An entry that this program would write in another way starts nothing useful.
    fn of_another(program: &str, executable: &str) -> Self {
        if program.is_empty() || program == executable {
            Self::Nothing
        } else {
            Self::OtherCopy(program.into())
        }
    }
}

#[cfg(any(target_os = "linux", test))]
pub(super) const LINUX_LAUNCH_SCRIPT: &str = r#"exec "$@""#;

#[cfg(any(windows, test))]
pub(super) fn windows_executable(executable: &str) -> Result<String> {
    anyhow::ensure!(
        !executable.contains(['"', '\0']),
        "ShareR's executable path cannot be represented in a Windows command line"
    );

    // argv[0] has its own quoting rules; backslashes remain literal, including
    // the extended-length path prefix. No shell is involved in a Run entry.
    Ok(format!("\"{executable}\""))
}

#[cfg(any(windows, test))]
pub(super) fn windows_command(executable: &str) -> Result<String> {
    Ok(format!("{} --background", windows_executable(executable)?))
}

/// The entry of version 0.1.0, which has put no quotes around the program.
#[cfg(any(windows, target_os = "linux", test))]
fn first_command(executable: &str) -> String {
    format!("{executable} --background")
}

/// The entry is approved. `Windows` starts it.
#[cfg(any(windows, test))]
pub(super) fn windows_entry(command: &str, executable: &str) -> Result<LoginEntry> {
    if command == windows_command(executable)? || command == first_command(executable) {
        return Ok(LoginEntry::ThisCopy);
    }

    let program = command
        .strip_prefix('"')
        .and_then(|command| command.split_once('"'))
        .map_or(command, |(program, _)| program);

    Ok(LoginEntry::of_another(program, executable))
}

#[cfg(any(windows, test))]
pub(super) fn windows_startup_approved(value: &[u8]) -> bool {
    let Some(state) = value.get(..4).and_then(|bytes| bytes.try_into().ok()) else {
        return false;
    };

    // StartupApproved stores state first, then a timestamp. A zero timestamp
    // does not make a disabled entry enabled.
    matches!(u32::from_le_bytes(state), 2 | 6)
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_argument(argument: &str) -> Result<String> {
    anyhow::ensure!(
        !argument.chars().any(char::is_control),
        "ShareR's startup argument contains unsupported control characters"
    );

    // Desktop Entry Exec quoting and the string-value escape layer both apply.
    // Escape literal percent signs so filenames cannot become field codes.
    let mut encoded = String::with_capacity(argument.len() + 2);

    encoded.push('"');

    for character in argument.chars() {
        match character {
            '\\' => encoded.push_str(r"\\\\"),
            '"' => encoded.push_str(r#"\\""#),
            '$' => encoded.push_str(r"\\$"),
            '`' => encoded.push_str(r"\\`"),
            '%' => encoded.push_str("%%"),
            other => encoded.push(other),
        }
    }

    encoded.push('"');

    Ok(encoded)
}

/// The way back from [`linux_argument`].
#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_unescaped(encoded: &str) -> Option<String> {
    let encoded = encoded.strip_prefix('"')?.strip_suffix('"')?;

    // No argument has control characters, so one of them can keep the place of a backslash.
    Some(
        encoded
            .replace("%%", "%")
            .replace(r"\\\\", "\0")
            .replace(r"\\", "")
            .replace('\0', r"\"),
    )
}

/// What stands before the program and after it.
#[cfg(any(target_os = "linux", test))]
fn linux_launcher() -> Result<(String, &'static str)> {
    let script = linux_argument(LINUX_LAUNCH_SCRIPT)?;

    Ok((format!("/bin/sh -c {script} ShareR "), " --background"))
}

#[cfg(any(target_os = "linux", test))]
fn linux_exec(executable: &str) -> Result<String> {
    let (before, after) = linux_launcher()?;

    Ok(format!("{before}{}{after}", linux_argument(executable)?))
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_desktop_entry(executable: &str) -> Result<String> {
    Ok(format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=ShareR\n\
         Comment=ShareR startup script\nExec={}\nIcon=sharer\nStartupNotify=false\nTerminal=false\n",
        linux_exec(executable)?
    ))
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_entry(data: &str, executable: &str) -> Result<LoginEntry> {
    let (before, after) = linux_launcher()?;
    // Desktops split other paths, or read them in another way, so this has never started them.
    let first =
        (!executable.contains([' ', '"', '\'', '\\', '%'])).then(|| first_command(executable));
    let mut in_entry = false;
    let mut program = None;
    let mut enabled = true;

    for line in data.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Exec" if first.as_deref() == Some(value.trim()) => {
                    program = Some(executable.to_owned());
                }

                "Exec" => {
                    program = value
                        .trim()
                        .strip_prefix(&before)
                        .and_then(|command| command.strip_suffix(after))
                        .and_then(linux_unescaped);
                }

                "Hidden" => enabled &= value.trim() != "true",

                "X-GNOME-Autostart-enabled" => enabled &= value.trim() != "false",

                "Type" => enabled &= value.trim() == "Application",

                _ => {}
            }
        }
    }

    Ok(match program.filter(|_| enabled) {
        None => LoginEntry::Nothing,
        Some(program) if program == executable => LoginEntry::ThisCopy,
        Some(program) => LoginEntry::of_another(&program, executable),
    })
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn launch_agent(executable: &str) -> Result<String> {
    let mut encoded = String::with_capacity(executable.len());

    for character in executable.chars() {
        match character {
            '&' => encoded.push_str("&amp;"),

            '<' => encoded.push_str("&lt;"),

            '>' => encoded.push_str("&gt;"),

            '"' => encoded.push_str("&quot;"),

            '\'' => encoded.push_str("&apos;"),

            '\t' => encoded.push_str("&#9;"),

            '\n' => encoded.push_str("&#10;"),

            '\r' => encoded.push_str("&#13;"),

            '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => {
                encoded.push(character);
            }

            _ => {
                anyhow::bail!("ShareR's executable path contains a character XML cannot represent")
            }
        }
    }

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>ShareR</string>\n\
         <key>ProgramArguments</key><array><string>{encoded}</string>\
         <string>--background</string></array>\n\
         <key>RunAtLoad</key><true/>\n\
         </dict></plist>\n"
    ))
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn launch_agent_entry(data: &str, executable: &str) -> LoginEntry {
    // Apple's plist tools emit a public DOCTYPE. Allow it without installing an
    // external entity resolver; reading a startup entry must never fetch a DTD.
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..roxmltree::ParsingOptions::default()
    };
    let Ok(document) = roxmltree::Document::parse_with_options(data, options) else {
        return LoginEntry::Nothing;
    };
    let root = document.root_element();
    let mut values = root.children().filter(roxmltree::Node::is_element);
    let Some(dictionary) = values.next() else {
        return LoginEntry::Nothing;
    };

    if !root.has_tag_name("plist") || !dictionary.has_tag_name("dict") || values.next().is_some() {
        return LoginEntry::Nothing;
    }

    let mut nodes = dictionary.children().filter(roxmltree::Node::is_element);
    let mut arguments = Vec::new();
    let mut run_at_load = false;
    let mut label_matches = false;
    let mut disabled = false;
    let mut program = None;

    while let Some(key) = nodes.next() {
        let Some(value) = nodes.next() else {
            return LoginEntry::Nothing;
        };

        if !key.has_tag_name("key") {
            return LoginEntry::Nothing;
        }

        match key.text() {
            Some("Label") => {
                label_matches = value.has_tag_name("string") && value.text() == Some("ShareR");
            }

            Some("Program") => {
                program = Some(plist_string(value));
            }

            Some("RunAtLoad") => run_at_load = value.has_tag_name("true"),

            Some("Disabled") => disabled = value.has_tag_name("true"),

            Some("ProgramArguments") if value.has_tag_name("array") => {
                arguments = value
                    .children()
                    .filter(roxmltree::Node::is_element)
                    .map(plist_string)
                    .collect();
            }

            _ => {}
        }
    }

    if !label_matches || !run_at_load || disabled {
        return LoginEntry::Nothing;
    }

    let program = program.unwrap_or_else(|| arguments.first().copied().unwrap_or_default());

    if program == executable && arguments == [executable, "--background"] {
        LoginEntry::ThisCopy
    } else {
        LoginEntry::of_another(program, executable)
    }
}

/// The words of a string, and nothing for every other value.
#[cfg(any(target_os = "macos", test))]
fn plist_string<'a>(value: roxmltree::Node<'a, '_>) -> &'a str {
    value
        .text()
        .filter(|_| value.has_tag_name("string"))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
