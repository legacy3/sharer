//! Command-line contract shared by desktop and headless use.

use std::{fmt, num::ParseIntError, path::PathBuf, str::FromStr};

use clap::{ArgGroup, Parser, ValueEnum};

use sharer::{
    MAX_HISTORY_PAGE_SIZE, MAX_LIFETIME_SECONDS, upload::UploaderKind, validate_lifetime,
};

/// What one command can upload. `--time` and `--no-copy` mean nothing without it.
const SOURCE: &str = "source";

/// Lightweight host-agnostic uploader.
#[derive(Parser)]
#[command(
    version,
    about,
    group(ArgGroup::new(SOURCE).args(["file", "clipboard", "screenshot"]).multiple(true))
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "boolean fields directly represent independent command-line switches"
)]
pub struct Cli {
    /// Start the desktop app without opening its window (used by login startup).
    #[arg(long, hide = true)]
    pub background: bool,

    /// Which graphics driver draws the desktop app.
    #[arg(long, value_enum, default_value_t)]
    pub renderer: RendererPreference,

    /// Do in the desktop app what one of its shortcuts does.
    ///
    /// Give this command to a key in the settings of your desktop if `ShareR` cannot hear it.
    /// The settings of the app decide how it uploads, so options for one upload are refused.
    #[cfg(feature = "desktop")]
    #[arg(
        long,
        value_enum,
        value_name = "ACTION",
        conflicts_with_all = [
            "file", "clipboard", "screenshot", "history", "init", "uploader", "uploader_url",
            "credential", "header", "json", "history_limit", "history_offset", "time", "no_copy",
        ]
    )]
    pub start: Option<Task>,

    /// File to upload. With no file or action, launch the desktop app.
    #[arg(
        value_name = "FILE",
        conflicts_with_all = ["clipboard", "screenshot", "history", "init"]
    )]
    pub file: Option<PathBuf>,

    /// Upload a copied file, image, or text without opening the GUI.
    #[arg(long, conflicts_with_all = ["screenshot", "history", "init"])]
    pub clipboard: bool,

    /// Capture and upload the display with the mouse pointer without opening the GUI.
    #[arg(long, conflicts_with_all = ["history", "init"])]
    pub screenshot: bool,

    /// List saved upload links and their deletion URLs.
    #[arg(long, conflicts_with = "init")]
    pub history: bool,

    /// Save an uploader provider or custom endpoint and exit.
    ///
    /// Until you choose one, uploads go to img.fish.
    /// It takes only images, videos, and sound, and does not say how long it keeps them.
    #[arg(
        long,
        value_name = "PROVIDER_OR_URL",
        conflicts_with_all = ["uploader", "uploader_url"]
    )]
    pub init: Option<String>,

    /// Override the saved provider for this upload.
    #[arg(long, value_name = "PROVIDER", conflicts_with = "history")]
    pub uploader: Option<UploaderKind>,

    /// Override the saved uploader endpoint for this upload.
    #[arg(long, value_name = "URL")]
    pub uploader_url: Option<String>,

    /// Provider credential, such as an Imgur client ID or s-ul API key.
    #[arg(long, value_name = "VALUE", conflicts_with = "history")]
    pub credential: Option<String>,

    /// Add one Custom-uploader request header, for example `Authorization: Bearer token`.
    #[arg(long, value_name = "NAME: VALUE", conflicts_with = "history")]
    pub header: Option<HeaderArgument>,

    /// Emit history as JSON for scripts.
    #[arg(long, requires = "history")]
    pub json: bool,

    /// Maximum history entries to return.
    #[arg(
        long,
        requires = "history",
        value_name = "COUNT",
        default_value_t = 20,
        value_parser = parse_history_limit
    )]
    pub history_limit: usize,

    /// Number of newest history entries to skip.
    #[arg(long, requires = "history", value_name = "COUNT", default_value_t = 0)]
    pub history_offset: usize,

    /// Custom-uploader deletion lifetime in seconds (1-604800); 0 requests no expiry.
    ///
    /// With 0, the server's own retention policy still applies.
    #[arg(long, requires = SOURCE, value_parser = parse_lifetime, value_name = "SECONDS")]
    pub time: Option<u32>,

    /// Do not replace clipboard text with the returned link.
    #[arg(long, requires = SOURCE)]
    pub no_copy: bool,

    /// Require a local SOCKS5 proxy for this upload or the entire desktop session.
    ///
    /// Looks on 127.0.0.1:9050 and :9150 and refuses direct fallback.
    /// This does not verify Tor routing or anonymity.
    #[arg(long = "require-proxy", visible_aliases = ["require-tor", "tor"])]
    pub require_tor: bool,
}

impl Cli {
    #[must_use]
    pub fn is_headless(&self) -> bool {
        self.file.is_some()
            || self.clipboard
            || self.screenshot
            || self.history
            || self.init.is_some()
            || self.uploader.is_some()
            || self.uploader_url.is_some()
            || self.credential.is_some()
            || self.header.is_some()
    }

    #[cfg(feature = "desktop")]
    #[must_use]
    pub const fn desktop_options(&self) -> DesktopOptions {
        DesktopOptions {
            show_on_start: !self.background && self.start.is_none(),
            task: self.start,
            renderer: self.renderer,
            require_tor: self.require_tor,
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg(feature = "desktop")]
pub struct DesktopOptions {
    pub show_on_start: bool,
    pub task: Option<Task>,
    pub renderer: RendererPreference,
    pub require_tor: bool,
}

/// What the desktop app can be asked to do, the same as with its shortcuts.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
#[cfg(feature = "desktop")]
pub enum Task {
    /// Capture a region.
    Region,
    /// Capture the full screen.
    Screen,
    /// Record a region, or stop the recording that runs.
    Recording,
    /// Upload what is on the clipboard.
    Clipboard,
}

impl fmt::Debug for Cli {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fields = formatter.debug_struct("Cli");

        #[cfg(feature = "desktop")]
        fields.field("start", &self.start);

        fields
            .field("background", &self.background)
            .field("renderer", &self.renderer)
            .field("file", &self.file)
            .field("clipboard", &self.clipboard)
            .field("screenshot", &self.screenshot)
            .field("history", &self.history)
            .field("init_configured", &self.init.is_some())
            .field("uploader", &self.uploader)
            .field("uploader_url_configured", &self.uploader_url.is_some())
            .field("credential_configured", &self.credential.is_some())
            .field("header", &self.header)
            .field("json", &self.json)
            .field("history_limit", &self.history_limit)
            .field("history_offset", &self.history_offset)
            .field("time", &self.time)
            .field("no_copy", &self.no_copy)
            .field("require_proxy", &self.require_tor)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub enum RendererPreference {
    /// Use the best driver that is available.
    #[default]
    Auto,
    /// Like auto, but report when only a software renderer is available.
    Gpu,
    /// Draw on the CPU with Mesa's software driver (Linux only).
    Software,
}

#[derive(Clone, Eq, PartialEq)]
pub struct HeaderArgument {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for HeaderArgument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HeaderArgument")
            .field("name", &self.name)
            .field("value", &"[redacted]")
            .finish()
    }
}

impl FromStr for HeaderArgument {
    type Err = HeaderArgumentError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (name, value) = value
            .split_once(':')
            .ok_or_else(|| HeaderArgumentError::new("missing ':' separator"))?;
        let name = name.trim();
        let value = value.trim_start();

        sharer::upload::validate_upload_header(name, value)
            .map_err(|error| HeaderArgumentError::new(error.to_string()))?;

        Ok(Self {
            name: name.to_owned(),
            value: value.to_owned(),
        })
    }
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("header must be a valid `Name: value` pair: {detail}")]
pub struct HeaderArgumentError {
    detail: String,
}

impl HeaderArgumentError {
    fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }
}

fn parse_lifetime(value: &str) -> Result<u32, CliLifetimeError> {
    let seconds = value.parse::<u32>().map_err(CliLifetimeError::NotInteger)?;

    validate_lifetime(seconds).map_err(CliLifetimeError::OutOfRange)
}

fn parse_history_limit(value: &str) -> Result<usize, CliHistoryLimitError> {
    let limit = value
        .parse::<usize>()
        .map_err(CliHistoryLimitError::NotInteger)?;

    if !(1..=MAX_HISTORY_PAGE_SIZE).contains(&limit) {
        return Err(CliHistoryLimitError::OutOfRange(limit));
    }

    Ok(limit)
}

#[derive(Debug, thiserror::Error)]
enum CliLifetimeError {
    #[error("lifetime must be a whole number of seconds: {0}")]
    NotInteger(ParseIntError),
    #[error(
        "lifetime must be 0 (server default) or between 1 and {MAX_LIFETIME_SECONDS} seconds: {0}"
    )]
    OutOfRange(sharer::LifetimeError),
}

#[derive(Debug, thiserror::Error)]
enum CliHistoryLimitError {
    #[error("history page size must be a whole number: {0}")]
    NotInteger(ParseIntError),
    #[error("history page size must be between 1 and {MAX_HISTORY_PAGE_SIZE}, got {0}")]
    OutOfRange(usize),
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "desktop")]
    use clap::{CommandFactory as _, error::ErrorKind};

    use super::*;

    #[test]
    fn accepts_positional_file_argument() {
        let cli = Cli::try_parse_from(["sharer", "capture.png", "--time", "60"]).unwrap();

        assert_eq!(cli.file, Some(PathBuf::from("capture.png")));
        assert_eq!(cli.time, Some(60));
        assert!(cli.is_headless());
    }

    #[test]
    fn rejects_lifetime_longer_than_a_week() {
        let error = Cli::try_parse_from(["sharer", "capture.png", "--time", "604801"]).unwrap_err();

        assert!(error.to_string().contains("between 1 and 604800"));
    }

    #[test]
    fn accepts_no_requested_expiry() {
        let cli = Cli::try_parse_from(["sharer", "capture.png", "--time", "0"]).unwrap();

        assert_eq!(cli.time, Some(0));
    }

    #[test]
    fn accepts_endpoint_initialization() {
        let cli = Cli::try_parse_from(["sharer", "--init", "https://example.test/upload"]).unwrap();

        assert_eq!(cli.init.as_deref(), Some("https://example.test/upload"));
        assert!(cli.is_headless());
    }

    #[test]
    fn accepts_builtin_provider_and_credential() {
        let cli = Cli::try_parse_from([
            "ShareR",
            "capture.png",
            "--uploader",
            "imgur",
            "--credential",
            "client-id",
        ])
        .unwrap();

        assert_eq!(cli.uploader, Some(UploaderKind::Imgur));
        assert_eq!(cli.credential.as_deref(), Some("client-id"));
    }

    #[test]
    fn accepts_custom_upload_header() {
        let cli = Cli::try_parse_from([
            "sharer",
            "capture.png",
            "--header",
            "Authorization: Bearer secret",
        ])
        .unwrap();

        assert_eq!(
            cli.header,
            Some(HeaderArgument {
                name: "Authorization".to_owned(),
                value: "Bearer secret".to_owned(),
            })
        );
    }

    #[test]
    fn rejects_unbounded_history_pages() {
        let error =
            Cli::try_parse_from(["sharer", "--history", "--history-limit", "1001"]).unwrap_err();

        assert!(error.to_string().contains("1000"));
    }

    #[test]
    fn background_startup_flag_still_selects_the_desktop() {
        let cli = Cli::try_parse_from(["sharer", "--background"]).unwrap();

        assert!(cli.background);
        assert!(!cli.is_headless());
    }

    #[test]
    fn proxy_flags_select_and_protect_the_entire_desktop_session() {
        for flag in ["--require-proxy", "--require-tor", "--tor"] {
            for background in [false, true] {
                let mut arguments = vec!["sharer", flag];

                if background {
                    arguments.push("--background");
                }

                let cli = Cli::try_parse_from(arguments).unwrap();

                assert!(!cli.is_headless());
                assert!(cli.require_tor);

                #[cfg(feature = "desktop")]
                {
                    let desktop = cli.desktop_options();

                    assert!(desktop.require_tor);
                    assert_eq!(desktop.show_on_start, !background);
                    assert_eq!(desktop.renderer, cli.renderer);
                }
            }
        }
    }

    /// Nothing would come of an option that never reaches the desktop app.
    #[test]
    #[cfg(feature = "desktop")]
    fn an_action_for_the_desktop_app_refuses_what_it_cannot_take_along() {
        for refused in [
            ["--time", "60"].as_slice(),
            &["--no-copy"],
            &["--json"],
            &["--history-limit", "5"],
        ] {
            let arguments = ["ShareR", "--start", "clipboard"].iter().chain(refused);
            let error = Cli::try_parse_from(arguments).unwrap_err();

            assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{refused:?}");
        }

        // The same is true for every option that comes later.
        let command = Cli::command();
        let find = |id| {
            command
                .get_arguments()
                .find(|argument| argument.get_id() == id)
        };
        let refused = command.get_arg_conflicts_with(find("start").unwrap());
        let taken = command
            .get_arguments()
            .filter(|argument| !refused.contains(argument))
            .map(|argument| argument.get_id().as_str())
            .collect::<Vec<_>>();

        assert_eq!(taken, ["background", "renderer", "start", "require_tor"]);
    }

    #[test]
    #[cfg(feature = "desktop")]
    fn an_action_for_the_desktop_app_opens_no_window() {
        for (name, task) in [
            ("region", Task::Region),
            ("screen", Task::Screen),
            ("recording", Task::Recording),
            ("clipboard", Task::Clipboard),
        ] {
            let cli = Cli::try_parse_from(["ShareR", "--start", name]).unwrap();
            let desktop = cli.desktop_options();

            assert!(!cli.is_headless());
            assert_eq!(desktop.task, Some(task));
            assert!(!desktop.show_on_start);
        }

        for headless in [["--screenshot"], ["capture.png"], ["--history"]] {
            let arguments = ["ShareR", "--start", "region"].into_iter().chain(headless);

            assert!(Cli::try_parse_from(arguments).is_err(), "{headless:?}");
        }
    }

    /// The file is installed by hand, and nothing else would notice a wrong command in it.
    #[test]
    #[cfg(feature = "desktop")]
    fn the_menu_of_a_linux_desktop_offers_every_action() {
        const ENTRY: &str = include_str!("../assets/linux/sharer.desktop");

        let tasks = ENTRY
            .lines()
            .filter_map(|line| line.strip_prefix("Exec="))
            .map(|command| {
                Cli::try_parse_from(command.split(' '))
                    .unwrap()
                    .desktop_options()
                    .task
            })
            .collect::<Vec<_>>();

        assert_eq!(
            tasks,
            [
                None,
                Some(Task::Region),
                Some(Task::Screen),
                Some(Task::Recording),
                Some(Task::Clipboard),
            ]
        );
    }

    #[test]
    fn proxy_flags_with_a_file_still_select_a_headless_upload() {
        for flag in ["--require-proxy", "--require-tor", "--tor"] {
            let cli = Cli::try_parse_from(["sharer", "capture.png", flag]).unwrap();

            assert!(cli.is_headless());
            assert!(cli.require_tor);
        }
    }

    #[test]
    fn renderer_defaults_to_auto() {
        let cli = Cli::try_parse_from(["sharer"]).unwrap();

        assert_eq!(cli.renderer, RendererPreference::Auto);
    }

    #[test]
    fn accepts_software_renderer_recovery_flag() {
        let cli = Cli::try_parse_from(["sharer", "--renderer", "software"]).unwrap();

        assert_eq!(cli.renderer, RendererPreference::Software);
        assert!(!cli.is_headless());
    }

    #[test]
    fn rejects_unknown_renderer() {
        let error = Cli::try_parse_from(["sharer", "--renderer", "warp-drive"]).unwrap_err();

        assert!(error.to_string().contains("invalid value 'warp-drive'"));
    }
}

#[cfg(test)]
mod presentation_tests;
