#![cfg_attr(windows, windows_subsystem = "windows")]

//! Desktop and headless entry point for `ShareR`.

#[cfg(feature = "desktop")]
mod app;
#[cfg(feature = "desktop")]
mod autostart;
mod cli;
#[cfg(feature = "desktop")]
mod hotkeys;
#[cfg(feature = "desktop")]
mod icon;
mod keep;
#[cfg(feature = "desktop")]
mod naming;
#[cfg(feature = "desktop")]
mod recording;
#[cfg(feature = "desktop")]
mod single_instance;
#[cfg(feature = "desktop")]
mod sound;
#[cfg(feature = "desktop")]
mod tray;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(feature = "desktop")]
mod update;

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use clap::Parser as _;
use cli::Cli;
use keep::{Kept, keep, refuges};
use sharer::{
    clipboard,
    config::AppConfig,
    history::HistoryEntry,
    presentation::safe_text,
    proxy::preferred_upload_route,
    storage::{PlatformStorage, capture_directory_needs_default, config_directory},
    upload::{
        UploadClient, UploadPayload, UploadTarget, UploaderKind, is_upload_unanswered,
        validate_uploader_url,
    },
};

/// Give the memory of large pictures back to the system at once.
///
/// Otherwise, glibc keeps up to two freed screens for every thread.
#[cfg(all(feature = "desktop", target_os = "linux", target_env = "gnu"))]
#[expect(
    unsafe_code,
    reason = "the allocator of the C library has no safe interface"
)]
fn return_large_buffers() {
    const LARGE: libc::c_int = 256 * 1024;

    // SAFETY: Called before any other thread exists, with a documented parameter.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, LARGE) };
}

fn main() -> ExitCode {
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        prepare_windows_console(true);
        error.exit()
    });

    #[cfg(all(feature = "desktop", target_os = "linux", target_env = "gnu"))]
    return_large_buffers();
    prepare_windows_console(cli.is_headless());
    let _clipboard_session = clipboard::ClipboardSession::new();
    let mut output = std::io::stdout().lock();
    let result = if cli.is_headless() {
        run_headless(&cli, &mut output)
    } else {
        run_desktop(&cli)
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,

        Err(error) => {
            prepare_windows_console(true);
            let mut error_output = std::io::stderr().lock();
            let _ = write_error(&mut error_output, &error);

            ExitCode::FAILURE
        }
    }
}

fn write_error(output: &mut impl std::io::Write, error: &anyhow::Error) -> std::io::Result<()> {
    writeln!(output, "ShareR: {}", safe_text(&format!("{error:#}")))
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "AttachConsole and standard-handle restoration require Win32 calls"
)]
fn prepare_windows_console(headless: bool) {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        },
    };

    if cfg!(feature = "desktop") && !headless {
        return;
    }

    // SAFETY: these APIs access process-owned standard handles. Existing handles
    // remain owned by the process; none are closed or used after being closed.
    unsafe {
        let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .map(|kind| (kind, GetStdHandle(kind)));
        let valid = |handle: windows_sys::Win32::Foundation::HANDLE| {
            !handle.is_null() && handle != INVALID_HANDLE_VALUE
        };

        if handles[1..].iter().all(|(_, handle)| valid(*handle)) {
            return;
        }

        // Never allocate a new console for a scripted invocation. Attaching can
        // replace the standard handles, so preserve each inherited pipe or file.
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);

        for (kind, handle) in handles {
            if valid(handle) {
                let _ = SetStdHandle(kind, handle);
            }
        }
    }
}

#[cfg(not(windows))]
const fn prepare_windows_console(_headless: bool) {}

#[cfg(feature = "desktop")]
fn run_desktop(cli: &Cli) -> Result<()> {
    app::run(cli.desktop_options())
}

#[cfg(not(feature = "desktop"))]
fn run_desktop(_cli: &Cli) -> Result<()> {
    bail!("desktop UI is not included in this build; rebuild with `--features desktop`")
}

fn run_headless(cli: &Cli, output: &mut impl std::io::Write) -> Result<()> {
    let storage = PlatformStorage::open()?;

    if cli.history {
        return write_history(cli, &storage, output);
    }

    if let Some(initializer) = &cli.init {
        let config = AppConfig::update(&storage, |config| {
            let target = initialized_upload_target(initializer, cli, config)?;

            apply_upload_target(config, target);

            // This takes the place of the first setup, which nobody has answered yet.
            // Only its answers may upload every capture that the desktop app takes.
            if !config.behavior.onboarding_complete {
                config.behavior.onboarding_complete = true;
                config.behavior.auto_upload_captures = false;
                config.behavior.save_captures = true;
            }

            Ok(())
        })
        .context("failed to configure the uploader")?;

        writeln!(
            output,
            "Uploader configured: {}",
            config.uploader_kind.name()
        )
        .context("failed to confirm uploader configuration")?;

        return Ok(());
    }

    let config = AppConfig::load(&storage)?;
    let target = upload_target_for_command(cli, &config)
        .context("configure an uploader with `ShareR --init PROVIDER_OR_URL` or use Settings")?;

    anyhow::ensure!(
        cli.time.is_none() || target.kind.supports_lifetime(),
        "--time is only supported by the Custom uploader"
    );

    let payload = if let Some(path) = &cli.file {
        UploadPayload::from_path(path)?
    } else if cli.clipboard {
        clipboard::read_payload()?
    } else if cli.screenshot {
        capture_headless(&config)?
    } else {
        bail!("no headless upload source was selected");
    };

    send(cli, &storage, &config, &target, payload, output)
}

/// Upload what a command has captured or found, and record it.
fn send(
    cli: &Cli,
    storage: &PlatformStorage,
    config: &AppConfig,
    target: &UploadTarget,
    mut payload: UploadPayload,
    output: &mut impl std::io::Write,
) -> Result<()> {
    let lifetime = cli.time.unwrap_or(config.lifetime_seconds);
    let refuges = refuges(&config_directory()?);
    let saved = if cli.screenshot && config.behavior.save_captures {
        save_screenshot(&mut payload, &config.capture_directory, &refuges)
    } else {
        None
    };

    if config.privacy.remove_exif && !cli.screenshot {
        payload.remove_exif().context(
            "nothing was uploaded, because \"Remove image metadata\" is on in the privacy settings",
        )?;
    }

    let filename = payload.filename.clone();
    let size_bytes = payload.len();
    // The first record follows the file at once: later, another capture can have its name.
    // The upload goes on without it, and is recorded at its end then.
    let first_record = |filename: &str, path: &Path| {
        let mut entry = HistoryEntry::local(filename.to_owned(), size_bytes, path);

        entry.id = storage.insert_new_capture(&entry).unwrap_or_default();
        entry
    };
    let mut screenshot = saved.as_deref().map(|path| first_record(&filename, path));
    // Nothing on this computer has it, so it has to outlive an upload that fails.
    // A signal ends the process without coming back here, as the README says.
    let only_copy = (cli.screenshot && saved.is_none())
        .then(|| payload.share())
        .flatten();

    // Everybody with the link can read the name that the host gets.
    #[cfg(feature = "desktop")]
    if cli.screenshot {
        payload.filename = naming::name_for_host(&payload.filename, &config.capture_naming);
    }

    let receipt = (|| -> Result<_> {
        let route = preferred_upload_route(cli.require_tor || config.privacy.require_tor)?;

        UploadClient::for_target(target, &route)?.upload(payload, lifetime)
    })();
    let entry = match receipt {
        Ok(receipt) => HistoryEntry {
            filename,
            size_bytes,
            ..HistoryEntry::from_receipt(receipt, saved.as_deref())
        },

        Err(error) => {
            if let Some(mut capture) = only_copy {
                let kept = keep(&mut capture, &refuges, UploadPayload::move_generated);

                screenshot = tell_refusal(kept).map(|path| first_record(&capture.filename, &path));
            }

            return Err(failed_upload(error, screenshot, |entry| {
                // The first record says all that there is to say about an ordinary failure.
                if entry.id != 0 && !entry.is_unanswered() {
                    return Ok(());
                }

                storage.complete_history_upload(entry, &mut entry.clone())
            }));
        }
    };

    persist_and_write_upload_result(output, &entry, |entry| match &screenshot {
        Some(first) => storage.complete_history_upload(first, &mut entry.clone()),
        None => storage.insert_history(entry).map(drop),
    })?;

    if !cli.no_copy
        && let Err(error) = clipboard::copy_link(&entry.link)
    {
        remark(&format!("The link could not be copied: {error:#}"));
    }

    Ok(())
}

fn persist_and_write_upload_result(
    output: &mut impl std::io::Write,
    entry: &HistoryEntry,
    persist: impl FnOnce(&HistoryEntry) -> Result<()>,
) -> Result<()> {
    let history_saved = persist(entry).is_ok();
    let link_written = write_public_link(output, &entry.link).is_ok();

    match (history_saved, link_written) {
        (true, true) => Ok(()),

        (false, true) => bail!(
            "upload succeeded and its public link was written, but saving it to history failed; \
             its deletion capability was not preserved"
        ),

        (true, false) => bail!(
            "upload succeeded and was saved to history, but writing its public link failed; \
             recover it from upload history"
        ),

        (false, false) => bail!(
            "upload succeeded, but neither its public link nor its history record could be written; \
             its deletion capability was not preserved"
        ),
    }
}

fn write_public_link(output: &mut impl std::io::Write, link: &str) -> Result<()> {
    let link = url::Url::parse(link).context("uploaded public link is invalid")?;

    writeln!(output, "{link}").context("failed to write uploaded public link")
}

/// Keep a screenshot in the chosen folder, or in another one.
///
/// The upload goes on either way, and scripts read only the link.
fn save_screenshot(
    screenshot: &mut UploadPayload,
    chosen: &str,
    refuges: &[PathBuf],
) -> Option<PathBuf> {
    // The first refuge is the default folder. It takes the place of a folder without a full path.
    let chosen = (!capture_directory_needs_default(chosen)).then(|| PathBuf::from(chosen.trim()));

    tell_refusal(keep(
        screenshot,
        chosen.iter().chain(refuges),
        UploadPayload::save_generated_copy,
    ))
}

/// Say why a folder has not taken the screenshot. Returns where it is.
fn tell_refusal(Kept { path, refusal }: Kept) -> Option<PathBuf> {
    if let Some(error) = refusal {
        let place = path
            .as_ref()
            .map_or_default(|path| format!(". It is at {} instead", path.display()));

        remark(&format!(
            "The screenshot could not be saved: {error:#}{place}"
        ));
    }

    path
}

/// Tell something that changes nothing about the result.
fn remark(text: &str) {
    use std::io::Write as _;

    let _ = writeln!(std::io::stderr().lock(), "ShareR: {}", safe_text(text));
}

/// Say why an upload has failed, and what became of the screenshot.
fn failed_upload(
    error: anyhow::Error,
    screenshot: Option<HistoryEntry>,
    record: impl FnOnce(&HistoryEntry) -> Result<()>,
) -> anyhow::Error {
    let Some(mut entry) = screenshot else {
        return error.context("upload failed");
    };

    if is_upload_unanswered(error.as_ref()) {
        entry.mark_unanswered();
    }

    let place = &entry.local_path;

    error.context(if record(&entry).is_ok() {
        format!(
            "the screenshot is saved at {place} and recorded in the upload history, but the \
             upload failed"
        )
    } else {
        format!(
            "the screenshot is saved at {place}, but it could not be recorded in the upload \
             history, and the upload failed"
        )
    })
}

fn initialized_upload_target(
    initializer: &str,
    cli: &Cli,
    config: &AppConfig,
) -> Result<UploadTarget> {
    let kind = if initializer.contains("://") {
        validate_uploader_url(initializer)?;
        UploaderKind::Custom
    } else {
        initializer.parse::<UploaderKind>()?
    };
    let mut target = config.upload_target_for(kind);

    if kind == UploaderKind::Custom && initializer.contains("://") {
        target.set_custom_url(initializer)?;
    }

    apply_cli_upload_overrides(&mut target, cli)?;
    target.validate()?;
    Ok(target)
}

fn upload_target_for_command(cli: &Cli, config: &AppConfig) -> Result<UploadTarget> {
    let kind = cli.uploader.unwrap_or(config.uploader_kind);
    let mut target = config.upload_target_for(kind);

    if let Some(endpoint) = &cli.uploader_url {
        target.kind = UploaderKind::Custom;
        target.credential.clear();
        target.set_custom_url(endpoint)?;
    }

    apply_cli_upload_overrides(&mut target, cli)?;
    target.validate()?;
    Ok(target)
}

fn apply_cli_upload_overrides(target: &mut UploadTarget, cli: &Cli) -> Result<()> {
    if let Some(credential) = &cli.credential {
        credential.trim().clone_into(&mut target.credential);
    }

    if let Some(header) = &cli.header {
        anyhow::ensure!(
            target.kind == UploaderKind::Custom,
            "--header requires the Custom uploader"
        );
        target.authorize_custom_header(&header.name, &header.value)?;
    }

    Ok(())
}

fn apply_upload_target(config: &mut AppConfig, target: UploadTarget) {
    config.uploader_kind = target.kind;
    config.litterbox_retention = target.litterbox_retention;
    config.uploader_url = target.custom_url;
    config
        .uploader_credentials
        .set_for_provider(target.kind, target.credential);
    config.upload_header_name = target.header_name;
    config.upload_header_value = target.header_value;
    config.upload_header_endpoint = Some(target.header_endpoint);
}

fn write_history(
    cli: &Cli,
    storage: &PlatformStorage,
    output: &mut impl std::io::Write,
) -> Result<()> {
    let entries = storage.history_page(cli.history_offset, cli.history_limit)?;

    write_history_entries(&entries, cli.json, output)
}

fn write_history_entries(
    entries: &[HistoryEntry],
    json: bool,
    output: &mut impl std::io::Write,
) -> Result<()> {
    if json {
        serde_json::to_writer_pretty(&mut *output, entries)
            .context("failed to write JSON history")?;
        writeln!(output).context("failed to finish JSON history")?;
    } else if entries.is_empty() {
        writeln!(output, "No uploads yet").context("failed to write history")?;
    } else {
        for entry in entries {
            writeln!(
                output,
                "{}\t{} bytes\texpires {}\n{}\ndelete: {}\n",
                safe_text(&entry.filename),
                entry.size_bytes,
                safe_text(&entry.expires_at),
                safe_text(&entry.link),
                safe_text(&entry.delete_url)
            )
            .context("failed to write history")?;
        }
    }

    Ok(())
}

#[cfg(feature = "desktop")]
fn capture_headless(config: &AppConfig) -> Result<UploadPayload> {
    let color_mode = if config.behavior.force_sdr_captures {
        sharer::capture::CaptureColorMode::Sdr
    } else {
        sharer::capture::CaptureColorMode::Automatic
    };
    let screen = sharer::capture::ScreenInUse::find();
    let (mut payload, text) = screen
        .capture(
            color_mode,
            config.behavior.capture_resolution,
            config.behavior.resize_quality,
        )
        .context("screenshot capture requires a graphical session")?;
    let filename_stem = naming::display_stem(&config.capture_naming, screen)?;

    payload.filename = sharer::capture::named_capture_filename(&filename_stem, &payload.filename);

    if let Some(text) = text {
        remark(&text);
    }

    Ok(payload)
}

#[cfg(not(feature = "desktop"))]
fn capture_headless(_config: &AppConfig) -> Result<UploadPayload> {
    bail!("screenshot support is not included in this build; file uploads work headlessly")
}

#[cfg(test)]
mod command_tests;

#[cfg(test)]
mod tests {
    use std::io;

    use sharer::config::ProviderCredentials;
    use sharer::upload::UploadReceipt;

    use super::*;

    #[cfg(not(feature = "desktop"))]
    #[test]
    fn proxy_session_without_desktop_support_fails_explicitly() {
        let cli = Cli::try_parse_from(["ShareR", "--require-proxy"]).unwrap();
        let error = run_desktop(&cli).unwrap_err();

        assert!(error.to_string().contains("desktop UI is not included"));
    }

    #[test]
    fn cli_provider_override_uses_only_that_providers_credential() {
        let config = AppConfig {
            uploader_kind: UploaderKind::Sul,
            uploader_credentials: ProviderCredentials {
                imgur: "imgur-secret".to_owned(),
                pixeldrain: "pixeldrain-secret".to_owned(),
                vgy: "vgy-secret".to_owned(),
                sul: "sul-secret".to_owned(),
            },
            ..AppConfig::default()
        };
        let imgur = Cli::try_parse_from(["ShareR", "--uploader", "imgur"]).unwrap();
        let litterbox = Cli::try_parse_from(["ShareR", "--uploader", "litterbox"]).unwrap();

        assert_eq!(
            upload_target_for_command(&imgur, &config)
                .unwrap()
                .credential,
            "imgur-secret"
        );
        assert_eq!(
            upload_target_for_command(&litterbox, &config)
                .unwrap()
                .credential,
            ""
        );
    }

    fn sensitive_entry() -> HistoryEntry {
        HistoryEntry::from_receipt(
            UploadReceipt {
                original_name: "capture.png".to_owned(),
                size_bytes: 42,
                link: "https://public.example/capture".to_owned(),
                delete_url: "SENSITIVE-DELETION-CAPABILITY".to_owned(),
                expires_at: "soon".to_owned(),
            },
            None,
        )
    }

    #[test]
    fn history_failure_does_not_expose_deletion_capability() {
        let mut output = Vec::new();
        let error = persist_and_write_upload_result(&mut output, &sensitive_entry(), |entry| {
            Err(anyhow::anyhow!(entry.delete_url.clone()))
        })
        .unwrap_err();
        let message = format!("{error:#}");

        assert!(message.contains("deletion capability was not preserved"));
        assert!(!message.contains("SENSITIVE-DELETION-CAPABILITY"));
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "https://public.example/capture\n"
        );
    }

    struct FailingWriter;

    impl io::Write for FailingWriter {
        fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("synthetic output failure"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn output_failure_points_to_history_without_exposing_deletion_capability() {
        let error = persist_and_write_upload_result(
            &mut FailingWriter,
            &sensitive_entry(),
            |_entry| Ok(()),
        )
        .unwrap_err();
        let message = format!("{error:#}");

        assert!(message.contains("recover it from upload history"));
        assert!(!message.contains("SENSITIVE-DELETION-CAPABILITY"));
    }

    #[test]
    fn history_and_output_failure_still_hide_deletion_capability() {
        let error =
            persist_and_write_upload_result(&mut FailingWriter, &sensitive_entry(), |entry| {
                Err(anyhow::anyhow!(entry.delete_url.clone()))
            })
            .unwrap_err();
        let message = format!("{error:#}");

        assert!(message.contains("neither its public link nor its history record"));
        assert!(!message.contains("SENSITIVE-DELETION-CAPABILITY"));
    }

    #[test]
    fn a_failed_upload_says_why_and_where_the_screenshot_is() {
        let screenshot =
            || HistoryEntry::local("capture.png".to_owned(), 7, "/x/capture.png".as_ref());
        let refused = || anyhow::anyhow!("the host does not answer");
        let mut recorded = None;
        let error = failed_upload(refused(), Some(screenshot()), |entry| {
            recorded = Some(entry.clone());

            Ok(())
        });
        let entry = recorded.unwrap();

        assert_eq!(entry.link, "");
        assert_eq!(
            format!("{error:#}"),
            "the screenshot is saved at /x/capture.png and recorded in the upload history, but \
             the upload failed: the host does not answer"
        );

        let error = failed_upload(refused(), Some(screenshot()), |_| anyhow::bail!("secret"));

        assert_eq!(
            format!("{error:#}"),
            "the screenshot is saved at /x/capture.png, but it could not be recorded in the \
             upload history, and the upload failed: the host does not answer"
        );

        let error = failed_upload(refused(), None, |_| panic!("there is nothing to record"));

        assert_eq!(
            format!("{error:#}"),
            "upload failed: the host does not answer"
        );
    }

    /// It would end up wherever the command runs, and the history could not find it later.
    #[test]
    fn a_screenshot_never_goes_into_a_folder_without_a_full_path() {
        let directory = tempfile::tempdir().unwrap();
        let refuge = directory.path().join("refuge");
        let relative = "folder-of-a-test-for-screenshots";
        let chosen = directory.path().join("chosen").display().to_string();

        for (folder, expected) in [
            ("", "refuge"),
            ("  ", "refuge"),
            (relative, "refuge"),
            (&chosen, "chosen"),
            (&format!(" {chosen} "), "chosen"),
        ] {
            let mut payload =
                UploadPayload::from_bytes(vec![1, 2, 3], "a.png".into(), "image/png".into());
            let saved = save_screenshot(&mut payload, folder, std::slice::from_ref(&refuge));

            assert!(
                saved
                    .as_ref()
                    .is_some_and(|path| path.starts_with(directory.path().join(expected))),
                "{folder:?}: {saved:?}"
            );
        }

        assert!(!Path::new(relative).exists());
    }

    #[test]
    fn a_screenshot_goes_into_another_folder_if_the_chosen_one_takes_none() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("file");
        let refuge = directory.path().join("refuge");
        let screenshot =
            || UploadPayload::from_bytes(vec![1, 2, 3], "a.png".into(), "image/png".into());

        // Nobody can create a folder in a file.
        std::fs::write(&file, "").unwrap();
        let chosen = file.join("captures");
        let mut payload = screenshot();
        let saved = save_screenshot(
            &mut payload,
            &chosen.to_string_lossy(),
            std::slice::from_ref(&refuge),
        )
        .unwrap();

        assert!(saved.starts_with(&refuge));
        assert_eq!(std::fs::read(saved).unwrap(), [1, 2, 3]);
        assert_eq!(
            save_screenshot(&mut screenshot(), &chosen.to_string_lossy(), &[]),
            None
        );
    }
}
