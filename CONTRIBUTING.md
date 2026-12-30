# Contributing to ShareR

Whether you are fixing a typo, adding a provider, or telling us the capture math is wrong, all of it helps. If you disagree with how something is done, that is even better. Open an issue or a PR.

ShareR is small enough that you can understand the part you care about without learning the whole application. UI work mostly lives in `src/ui/`, and what the UI shows is decided in `src/app/`. Capture work lives in `src/capture/`. Upload work lives in `src/upload/`. Start there and follow the types outward only when you need to.

## Getting set up

ShareR requires Rust 1.100 or newer; `rust-toolchain.toml` pins the exact version that CI uses. The default build is headless and avoids graphical dependencies:

```bash
cargo build
```

Build the desktop application with:

```bash
cargo build --features desktop
```

Ubuntu needs the desktop development libraries first:

```bash
sudo apt install libasound2-dev libayatana-appindicator3-dev libfontconfig-dev libgbm-dev libgtk-3-dev libpipewire-0.3-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
```

The build also needs a C compiler and libclang for `bindgen`, for example from `build-essential` and `clang`.

On Windows, use the MSVC Rust toolchain and install Visual Studio Build Tools with the **Desktop development with C++** workload and a Windows SDK. The desktop build also needs:

- CMake on `PATH` for the native UltraHDR and libjpeg-turbo build.
- LLVM/libclang for `bindgen`; set `LIBCLANG_PATH` if `libclang.dll` is not found automatically.
- Either an MSYS `patch` on `PATH` or `ULTRAHDR_SKIP_PATCHES=1`. The Windows CI sets the variable because the crate's patch only adds an opt-in threadless build, which the desktop build does not use.

The headless build needs none of these.

The macOS desktop build targets macOS 14 and is compiled separately for Apple silicon and Intel Macs.

Some checks use small standalone tools:

| Tool                                                                             | Used for                        |
| -------------------------------------------------------------------------------- | ------------------------------- |
| Prettier                                                                         | Markdown formatting             |
| Rulewright                                                                       | Repository-specific Rust rules  |
| shfmt                                                                            | Screenshot generator formatting |
| ShellCheck                                                                       | Screenshot generator linting    |
| actionlint                                                                       | GitHub Actions workflow linting |
| ImageMagick, Python 3, SQLite, Xvfb, Openbox, xdotool, and Mesa's Vulkan drivers | Screenshot generation           |

## Day-to-day commands

```bash
cargo build --features desktop              # build the app
cargo test --lib --bins --tests             # test the headless build
cargo test --features driver --lib --bins --tests
cargo clippy --all-targets                   # lint the headless build
cargo clippy --features desktop --all-targets
cargo clippy --features driver --all-targets # lint the UI tests too
cargo bench --bench memory                   # check allocation boundaries
rulewright --strict                          # repository rules
```

The `driver` feature is `desktop` plus GPUI's test support, which the UI tests need. With `desktop` alone those tests are left out without a message. Never build a release with `driver`; CI checks that the test support does not reach the desktop build.

For memory-constrained machines and WSL, use the existing CI profile and one compiler job for desktop builds and tests:

```bash
cargo build --profile ci --jobs 1 --config profile.ci.package.sharer.opt-level=0 --features desktop --bin ShareR
cargo test --profile ci --jobs 1 --config profile.ci.package.sharer.opt-level=0 --features driver --lib --bins --tests
```

The CI profile disables debug symbols and incremental compilation; the override also disables ShareR's development optimization. A job limit reduces concurrent compiler work but is not a memory cap; use an OS or container memory limit when sharing RAM with other applications.

Run `cargo fmt` before committing. The full gate used for a final check is listed under [Before you open a PR](#before-you-open-a-pr).

## Where things live

| Path                | What it is                                                              |
| ------------------- | ----------------------------------------------------------------------- |
| `src/capture/`      | Platform capture, coordinates, color conversion, encoding, and resizing |
| `src/app/`          | Desktop coordination, jobs, UI lifecycle, and region selection          |
| `src/ui/`           | Pages, dialogs, region overlay, shared widgets, theme, and UI tests     |
| `src/upload/`       | Streaming payloads, metadata removal, and uploader providers            |
| `src/storage.rs`    | SQLite settings and paginated upload history                            |
| `assets/fonts/`     | Bundled Archivo cuts, their source and checksums, and license           |
| `tests/fixtures/`   | Licensed reference images used by transformation tests                  |
| `docs/screenshots/` | README screenshots and their generator                                  |

### Words in the code

The interface has names of its own. The same word means the same thing in every file:

| Word           | What it means                                                                 | Where                                                      |
| -------------- | ----------------------------------------------------------------------------- | ---------------------------------------------------------- |
| Bench, exhibit | The dark area with rulers, and what lies on it                                | `src/ui/widgets/bench.rs`                                  |
| Ruler, flag    | The measured edge of the bench, and the number that stands on it              | `src/ui/widgets/ruler.rs`                                  |
| Readout        | The column with facts and actions about one capture                           | `src/ui/capture/readout.rs`, `src/ui/history/readout.rs`   |
| Deck           | The keys below the bench that start something                                 | `src/ui/capture/deck.rs`                                   |
| Strip          | The one line between bench and deck for what comes first                      | `src/ui/capture/strip.rs`                                  |
| Band           | A line above the save bar of Settings that opens and closes                   | `src/ui/settings/bands.rs`                                 |
| Slip           | The small window that tells something while the main window is away           | `src/app/slip.rs`, `src/ui/slip.rs`                        |
| Place          | Where a capture is: on this computer, public, or not public yet               | `src/ui/widgets/place.rs`, `src/ui/places.rs`              |
| Verb, subject  | Something that can be done, and the capture it is done with                   | `src/ui/widgets/verbs.rs`                                  |
| Landing        | A new capture on its way from the screen to the bench                         | `src/app/landing.rs`                                       |
| Flight, pose   | A picture that moves between two places of the window, and how it lies on one | `src/ui/widgets/bench/flight.rs`, `src/ui/widgets/pose.rs` |
| Status, notice | How things stand or how a job has ended, and the answer to one action         | `src/app/state.rs`                                         |
| Told           | A status or notice with a number, so that the same words can be news twice    | `src/app/told.rs`                                          |
| Effect         | Something that `Desktop` wants from the platform, such as a window            | `src/app/desktop.rs`                                       |

## A few rules that matter

**Keep headless builds headless.** Desktop dependencies stay behind the `desktop` feature and platform-specific code stays behind target configuration.

**Do not hide copies.** Ordinary files stream from disk. Generated captures move into the upload body. Only the file of a recording is copied on purpose, if it is both saved and uploaded. A change that silently duplicates a large image or recording is a regression even if it looks fast in a small test.

**Do not invent another control style.** Shared controls belong in `src/ui/widgets/`. Colors, typography, and shared measurements belong in `src/ui/theme.rs`. Render UI changes in a desktop session because a passing UI test is not a visual test.

**Give text the room it needs.** The size of text follows the system. Set a length that holds text in `rems`, or pass it through `grown` from `src/ui/theme.rs`, and look at the page at 150%. High contrast has colors of its own there, and the tests next to them check every pair.

**Use one word for one thing.** Texts are plain American English: capture (a screenshot or a recording), entry (in the history), host (where uploads go), public link, deletion link. A control says what it does in a few words, and a help text adds only what the label does not say. Labels of settings live in `src/ui/changes.rs`, labels of actions in `src/ui/widgets/verbs.rs`, and words that several views need in `src/ui/words.rs`. Say **this PC** or **this Mac** through `presentation::by_system`.

**Keep decisions out of the views.** Code in `src/ui/` shows a `UiState` and calls `Desktop` in `src/app/`, which decides and can be tested without a window. Start animations only for something that changed: an idle window must not redraw.

**Keep view preferences separate from settings drafts.** **Show all options** discloses more controls of the same configuration. Turning it on or off persists only that preference immediately; it must preserve the draft, exact hidden values, and active privacy requirements. Save and Discard still control operational settings.

**Keep first-run upload consent explicit.** Fresh desktop setup starts with **Keep captures on this PC** selected, which saves captures and turns automatic uploads off. Only **Upload every capture** may enable them; choosing a host for the Upload button must not. Going back to **Keep captures on this PC** also gives up the host that was chosen for the uploads, and the last step names the one that is saved. `ShareR --init` finishes the first setup without asking, so it turns automatic uploads off as well. Consent belongs to the host on screen: store both together, also when another process has stored another host meanwhile. A host that was chosen in the setup only for the Upload button counts in the same way, even if it is the one that the app knew before. Preserve completed configurations and begin setup replay with their saved choices; the first-run staging rule must not silently rewrite existing settings or redefine explicit Reset behavior. The only exceptions are a profile that nothing but `ShareR --init` of version 0.1.3 has set up, and one that neither saves nor uploads captures: their setup opens again, because nobody was asked there. The second one saves captures from then on. Nobody can choose it, but it is left of version 0.1.0 if uploads were all that it did, because no setting said so.

**Redistribute bundled font licenses.** The desktop app embeds cuts of Archivo. Its provenance and checksums live in `assets/fonts/README.md` in the source tree. Keep `ARCHIVO-OFL.txt` in Linux, Windows, and macOS packages, including test artifacts, and inside the macOS app's Resources directory so the notice stays with a moved app bundle.

**Treat deletion URLs as secrets.** They are capabilities, not ordinary public links. Do not put real endpoints, credentials, deletion URLs, or user paths in tests, screenshots, logs, or documentation. A host can send back what it was sent, so every text of a host goes through `src/upload/secrets.rs` before it becomes part of an error.

**Redistribute the notices of third parties.** The desktop app links GPUI and GPUI Kit and uses Lucide icons. Keep `THIRD-PARTY-NOTICES.txt` and `LUCIDE-LICENSE.txt` in the same places as the font license. `.github/scripts/check-notices.py` finds a crate whose license asks for a notice of its own, such as a BSD license: add it with its copyright lines to section 6. It also reads the sources, and finds a file from elsewhere that brings a BSD license into a crate with another one. A file under any other license is found by nobody, and neither is a holder who is named only in a source file: look for both before you add a crate, above all in C code, and add them to section 6 as well. The copyright lines in the license files of all other crates belong in section 8. A new or updated crate can change them, and the script then prints which lines are missing and which ones no crate has any more.

**Keep the repaired crates until there are newer ones.** `patches/` has copies of crates, each with repairs that its `README.md` describes. GPUI uses three of them: `accesskit_unix` talks to screen readers on Linux, `gpui_platform_windows` draws the windows on Windows, and `accesskit_macos` talks to VoiceOver on macOS. cap-std uses `cap-primitives`, which renames and removes files. `[patch.crates-io]` in `Cargo.toml` puts them in the place of the releases. When Cargo reports that a patch is not used in the crate graph any more, look whether the newer release has the repairs, and remove the copy with its line. Check them by hand after a change:

- `accesskit_unix`: run ShareR with Orca, open Settings, go back to Capture, and open Settings again. Orca has to name every control on the second visit too.
- `gpui_platform_windows`: minimize ShareR on Windows, change the resolution of the display, and bring ShareR back. Its page has to fill the window.
- `accesskit_macos`: use a Mac with a Touch Bar, or one whose screen is mirrored to an iPad that shows the Touch Bar. Turn on VoiceOver, then close the window of ShareR and open it again, ten times. ShareR has to stay in the menu bar, and VoiceOver has to name the controls each time.
- `cap-primitives`: run `cargo test --lib` on Windows with `TMP` set to a folder on a share, such as `\\localhost\C$\Temp`. Captures, recordings, and a damaged database have to get their names there.

**Keep the repaired clipboard until arboard has the same.** `patches/arboard` is a copy of the crate that reads and writes the clipboard, and its `README.md` says what differs and when the copy can go. `tests/clipboard_lifetime.rs` plays another app under X11 and checks what ShareR reads and offers there. Check the rest by hand. On Windows, copy a text, and then a recording with **Copy file**: pasting into Notepad must insert nothing. For Wayland, use a Sway of its own: started from your desktop, it opens in a window. Run `wl-copy --foreground test & owner=$!` in it. Once `wl-paste` prints `test`, stop `wl-copy` with `kill -STOP $owner`, and run `ShareR --clipboard --uploader-url http://127.0.0.1:9/upload`: ShareR has to give up after ten seconds. End `wl-copy` with `kill -KILL $owner`, also after an error.

**Say where a picture comes from.** `assets/example.jpg`, `assets/mark.svg`, and `assets/macos/menu-bar.png` were drawn for ShareR and are under its MIT License; the text in the example is set in Archivo. Add only pictures of which the same can be said, or keep their license beside them.

## Capture backends

A region screenshot is one captured moment. `freeze_displays` takes a picture of every display before the overlays open, and the overlays own these pictures. The overlay, the picture that moves to the Capture page, and the file all show the same pixels. Never capture the desktop again after the choice: it has moved on by then. Region recordings are the exception. They use the frozen picture only for the selection and then open a live source.

Nothing of ShareR may be in that moment, and nothing else may show between the overlays and the main window. The window and the slip have to be gone before `freeze_displays`. Windows hides the window without an animation, and under X11 it becomes transparent first because some compositors fade it. Under Wayland no program can hide its window, and none can say where the next one opens. For a screenshot the main window therefore stays where it is and draws nothing, see `src/ui/veil.rs`. A frame that the compositor draws around it stays in the picture, and so does the empty tile of a tiled layout: closing the window would move all the others, and it would come back in another place. For a recording it stays only if it stood behind another program. One in use would keep the keyboard for minutes and show nothing for it, so it is closed then, and so is one in full screen, because many compositors draw black behind that. `Absence::may_leave_it_empty` in `src/app/shell.rs` has these rules. A closed window can still fade, because it cannot refuse an animation there. A window that stood behind another program goes back behind it after the capture (`HiddenWindow::show_aside`), and the keyboard goes back to that program. `src/app/shell/afterglow.rs` knows how long each of these and the menu of the tray may still be seen, and every capture waits for the rest of that time. A window that is about to appear cannot be taken away yet, so a capture lets the window manager show it first, for a second at most. If nothing of ShareR was there, a shortcut takes the picture at once.

After the choice of a screenshot the overlays turn into the untouched desktop and stay until the window behind them has drawn a frame, or for 300 ms at most. A window that was closed and opens again has to draw two, because a compositor may show only the second one. GNOME under Wayland is the exception: it has no layer for overlays and would give the window another place, so they close first. They also close first for a recording, which films the desktop itself. Its window comes back beside the recorded region if it does not cover any of it, and with the result otherwise.

A line around the region shows what is recorded (`src/app/native/frame.rs`). It is made of four small windows of the system, because one large window would cost memory and could swallow clicks. Windows and macOS leave them out of the recording. X11 and Wayland cannot, so there every bar has to lie outside of the region, and is missing where the display ends. A Wayland compositor places windows in whole units of its own, so `CapturedScreen::region_in_units` rounds outwards. Never use the size of a display from gpui for that: it rounds the scale of the display. The slip about a recording goes into a corner that is not recorded (`Native::slip_beside`), or to another display. A Wayland compositor does not say how much room its panels take, so the corner has to be clear with a margin. If nothing else can stop the recording, that slip stays until the end, and the window comes back only if there is no such corner.

The recorder asks for the displays once more after the choice. So it gets a `ChosenRegion`, which knows where the display of the region was, how large it was, and who gave the picture of it. A Wayland compositor can run in a window of an X11 desktop, with a display of the same size at the same place. So a region from a compositor is only recorded through a compositor, and one from an X server only through an X server. If the display is not there any more, the recording ends with a message before it begins. Two displays of the same size that have changed places in that time are only told apart by the name of their connector, such as `DP-1`, which Wayland compositors give. Under X11, only the places and sizes are compared. With an old compositor that gives no names, the number in its list has to be the same as well, because some report the same place for every display. Never make up a name from the order of the displays, because it can change.

macOS uses ScreenCaptureKit for full-display pixels, window metadata, and persistent recording streams. A static screen may produce idle callbacks without a new image, so recording retains the latest native sample until a new frame arrives. Interactive region screenshots use the system `screencapture` picker, which also takes windows and shows the live desktop, and currently ignore logical-size and resize-quality preferences. ShareR ends the picker when a shortcut, a command, or quitting takes the selection back: with an interrupt signal, and with force if the picker is still there after half a second. If the picker has ended by itself before that, its picture is kept, as a choice in the overlays is. The overlay of ShareR serves only recordings there. The recording selector currently presents the primary display; logical recording size uses ScreenCaptureKit's scaling rather than the screenshot resize filter.

Windows uses Windows Graphics Capture, through windows-capture; xcap only lists the displays and windows there. HDR displays are captured as half floats and all others as 8-bit colors. Every capture gets a graphics device of its own, because one that was kept is of no use any more after the driver was updated or restarted. For a selection the captures of all displays start at the same time, so that they show the same moment. DXGI decides whether a display is HDR. Advanced Color alone does not, because it also manages the colors of ordinary displays, where 1.0 is the white of the display and not 80 nits. The white of ordinary windows on an HDR display is the SDR white level that Windows reports. An HDR file is written if some channel is above 80 nits, or above that white if it is darker. The file has no nits: a viewer multiplies its light by the white of the display it is on. So light goes to the encoder as a share of white, not in nits, and an ordinary window looks like every other window there. The brightest tones of the standard picture, the one inside the file and the one of a PNG, are compressed only if more than one in 10,000 pixels has a channel more than 1% above white, since programs that draw in 10 bit round white up by less. Neither those few pixels nor light above the maximum that DXGI reports for the display set the scale; games write sparks of 10,000 nits that no display shows, and everything else would pay for them. Compression starts at 80% of white for a small highlight, and as low as 35% if most of the picture is brighter than white. The overlay of a selection compresses nothing, so that ordinary windows look like they did a moment before; whatever is brighter than white is plain white there, and only the file has its detail. Channels below zero, which stand for colors outside of sRGB, are cut off: both kinds of file have the primaries of sRGB. The frame callback only copies, because Windows calls it from a handler that a panic must not cross; everything else happens on the thread that waits for the frame.

A recording on Windows keeps one capture open (`src/capture/windows/film.rs`). Windows sends a picture only when something changes. The callback lets the graphics chip copy the region out of it, and the recorder reads the newest copy whenever a frame is due. If there is none, `RegionCapturer::capture_rgba` returns nothing, and the last frame stays for longer. A recording holds no HDR. Its frames are drawn like the standard version of a screenshot, but the room for light above white changes slowly (`scrgb::Iris`): if every frame got what it needs, text beside an HDR video would flicker.

Under X11, ShareR reads screenshots, frozen displays, and region recordings from the X server itself, in physical pixels (`src/capture/x11.rs`). The displays are the monitors of RandR, because not every one of them has an output of its own. `src/capture/x11/pixels.rs` knows how a screen with 15, 16, 24, or 30 bits stores its colors. xcap mixes physical and scaled pixels there. It still lists the windows, and stands in on screens with other pixels, such as those of a palette. Nothing is recorded through it on a scaled desktop, because the region would be another one. Window managers list the windows of all virtual desktops, and `Desktop::windows` leaves out those that nobody sees. Most unmap them, Mutter only marks them as iconic, and KWin does neither, so the number of their desktop counts as well. i3 and herbstluftwm show a different desktop on each display, so a window with another number can still be on the screen. `VirtualDesktops` tells the two kinds apart by the places that a window manager gives its desktops.

Under Wayland, `src/capture/wayland/` copies each display through `wlr-screencopy` where the compositor has it, and asks the screenshot portal otherwise: once for a selection, and never again after the choice. The picture says how many pixels a display has; the compositor says where it is. Never ask the X server inside a Wayland session for either, because it does not know the scale. A recording repeats the same copy, so it needs `wlr-screencopy`; opening an interactive screenshot portal for every frame is not a recording pipeline.

`Abilities` in `src/app/state.rs` says once at the start whether shortcuts and recordings work on this desktop. A tray can come and go, so its state changes while ShareR runs. The interface leaves out what does not work, or says why, and never promises it.

## Memory contracts

These are tested boundaries, not aspirations:

| Operation                                   | Boundary                                           |
| ------------------------------------------- | -------------------------------------------------- |
| Validate an upload lifetime                 | 0 allocations                                      |
| Hand an owned 4 MiB capture to the uploader | 0 allocations                                      |
| Wrap an owned 4 MiB recording for upload    | 1 allocation under 128 bytes, buffer is not copied |
| Reduce a chosen region for the window       | Peak heap below twice the reduced picture          |
| Prepare a sparse 64 MiB file for streaming  | Less than 16 KiB allocated                         |
| Clean a 32 MiB file-backed image            | Peak heap below 128 KiB; source stays unchanged    |
| Stream a 16 MiB multipart upload            | Peak heap below 2 MiB                              |
| Move a receipt into history                 | 0 allocations                                      |
| Read an uploader response                   | Hard limit of 64 KiB                               |
| Publish upload progress                     | At most 101 observations                           |
| SQLite page cache                           | 512 KiB target                                     |
| Render upload history                       | 25 entries per page                                |

A frozen desktop is held once, in the pictures of the overlays. Beside them lie the half floats of every HDR display with something brighter than 80 nits, eight bytes for each pixel. The light of the other displays is released when the chosen part is cut out, and the pictures when the overlays are closed. Only the chosen part stays until its file is written.

Closing to the tray removes the GPUI window, its rendered history, and every decoded picture when no settings draft or setup session is open. Unsaved settings and setup stay in a hidden window so reopening preserves the user's work. Actually quitting with unsaved settings asks whether to discard them; canceling returns to Settings. With a tray, closing the window never ends running work; `src/app/quitting.rs` decides what quitting asks and when it happens. GPUI keeps the graphics device and its driver for the lifetime of the process. On Linux with glibc, ShareR fixes the size from which freed buffers go straight back to the system; otherwise every thread that held a screen would keep some. Allocator and operating-system working-set pages may remain resident after UI objects are freed.

`src/app/slip.rs` decides what the desktop tells while the main window is away, and `src/ui/slip.rs` draws it in a small window of its own. That window and the thumbnail in it exist only while there is something to tell, and it leaves the screen before every capture. A failure is told there as well, with one button for the step that helps, and stays until the pointer has been on it. Only a question brings up the main window, or a failure that no slip can show. Use `Desktop::bring_up_window` for that wherever a picture may be being taken at that moment, because it waits for its end; request `Effect::ShowWindow` directly only where `Work` rules that out. For news that nobody has asked for, request `Effect::OfferWindow` there: under X11, the other one takes the keyboard from the program in use, and under Wayland it does not wait for a display, without which some compositors crash. A window that nobody has asked for also waits for the end of a recording.

Whatever changes while the focus stays where it is has to be told to screen readers as well. `src/ui/voice.rs` compares what each topic has to say with what it said before, and hands the news to a live region in the main window. Something new gets a function in its page that returns `News` in the words of the page, and an entry in `TOPICS`. Steps are told, percentages are not.

A capture must never be lost. The worker tries the capture folder, then the folders it was started with as refuges, and `src/app/held.rs` keeps the bytes in memory if none of them takes the file. That can happen to several captures, and none of them replaces another one. `UploadPayload::save_generated_copy` gives a file its name only once it is complete, because the system can end ShareR at any time. The drive has to confirm that first, because one in the network can take every byte and tell only afterwards that it is full. A recording takes longest, so it is written into the folder `Unsaved`, and a finished one stays there until it is saved or discarded. An upload is enough if it was not to be saved. `src/recording/draft.rs` finds what is left there at the next start. ShareR saves it as soon as what it was started for has ended, also if that was canceled or has failed. Only a result with a file stays on the page if its upload was canceled or has failed, or if something else about it has to be read. The recording then waits until the next capture or upload has ended. Quitting asks only about captures without a file. It waits for the one that is being saved, but not for the recordings behind it, because the next start finds them. The folder `Unsaved` is beside the settings, because the lock that keeps a second ShareR away from them has to cover it as well. Windows is the exception: it can copy the settings to a server at every sign-out, so the folder is with the data of this computer there.

A recording that is only saved is moved out of `Unsaved`, if its folder is on the same drive. One that is uploaded as well is copied, because anybody can change the saved file, and the host has to get what was recorded. The upload reads the first file, which loses its name as soon as the copy is complete, so no start saves it once more. If the capture folder takes no copy, for example because its drive is full, the recording stays in `Unsaved` until the upload is over. Then ShareR tries to move it, first into the capture folder and then into the refuges. No refuge gets a copy before that, because it could fill the same drive once more, or be on another one although the capture folder can still take the file itself.

The next start takes up an unfinished recording as well, which has `.part` behind its name. It is closed after the last picture that is complete, and a file without one is deleted. Both formats allow that: `src/recording/webp/container.rs` finds the frames of a WebP one after the other, and FFmpeg writes an MP4 in fragments of about a second. An MP4 loses what comes after its last fragment, and its picture for the lists. A WebP loses only the time for which its last frame was seen, so that frame stays for a second. A recording also keeps `.part` if it cannot be completed at its end. A full drive with btrfs refuses that, because every change needs new room there. It would refuse a repair as well, so that waits for the next start. So does an MP4 on Windows whose FFmpeg cannot be ended, because it may still write. After a power cut or a crash of the system, everything is missing that had not reached the drive yet, which can be the last half minute. ShareR does not force the file onto the drive, because that would keep the drive busy during the whole recording. If the folder takes no file, a recording goes into a temporary file without a name, because that is better than no recording. It is saved and uploaded like any other, and quitting asks about it, but no start finds it if the system ends ShareR before that.

An animated WebP is written frame by frame into such a file. `src/recording/webp/changes.rs` finds the rectangle that is different from the frame before, `encoder.rs` encodes it on one of at most four threads, and `container.rs` appends the results in their order. The rectangle consists of whole blocks of the encoder, because anything smaller leaves a shadow of what has moved. If all threads are busy, capturing waits, so memory stays bounded, and `Pace` tells the user when that made the recording clearly too slow. RGBA input is limited to 32 MiB per frame. Encoded output is configurable from 1 to 3 GiB, below WebP's 32-bit container-size limit; this does not promise a fixed process RSS ceiling.

ShareR cannot decode an MP4. `src/recording/cover.rs` therefore adds a `uuid` box to the end of a finished recording, with its size, its duration, and its first frame as a JPEG. Players skip a box of a type that they do not know. `src/app/picture_file.rs` finds it from the last bytes of the file, however long that is. Before an upload, `src/upload/metadata/video.rs` compares every box of an MP4 file with what FFmpeg and ShareR write into a recording. Anything else leads to the question whether the file is uploaded with its metadata, so another option for FFmpeg can need a change there. The tests that need FFmpeg notice that. Nobody looks into the encoded pictures: encoders write their settings between them, and a program could hide anything there, but only a file that names the encoder of ShareR, libx264 in FFmpeg, gets that far, and only with as many bytes as it lists as pictures.

The latest-result preview uses one background decoder worker and bounded request/result queues. It accepts regular PNG, JPEG, WebP, and GIF files up to 96 MiB, limits either image dimension to 32,768 pixels, limits total pixels to 50,331,648, and rejects decoded image data above 144 MiB. Beyond that only the head of a file is read, for its dimensions. The retained BGRA picture is at most 2560 × 1600. Copies of half the size each keep small lines when it is drawn smaller, and all of them together stay below 21 MiB. The pictures of history records are decoded within the same input limits, at most three at the same time, only one of them if it takes more than 64 MiB, and at most 512 × 320; of a very tall one only the top is kept. The part of a frozen display that was chosen as a region is reduced to the same 2560 × 1600 and stays only until its file can be shown. A video cannot, so its region stays in place of the preview until another capture comes or the window closes. The decoder receives a 288 MiB allocation budget; this is a best-effort decoder limit, not a guarantee about process RSS or every codec allocation. Stale results must never replace a newer artifact, and oversized or unsupported files must retain their ordinary file actions. A picture must never differ from what an upload would send: `glance_at_files` in `src/app/disk.rs` compares the size and the time of each shown file when the window comes back and when an upload starts. The upload itself carries the `Stamp` of the picture that was seen last, and the worker compares it with the file that it has opened. If they differ, it sends nothing, and the page shows the new picture and says so. An upload of a capture reads it with `UploadPayload::from_capture`, which follows no link out of the folder.

## UI tests

The tests of the interface live in `src/ui/tests/`, one file per page and one `mod` line for each in `src/ui/tests.rs`. They need the `driver` feature, but no display:

```bash
cargo test --features driver --bin ShareR ui::tests::capture
```

`harness::TestApp` opens the real main window on GPUI's test platform, over a controller that only records what the platform would have to do. A test clicks and presses keys, then checks what the window shows, what the state is, and which effects were asked for. It finds elements by id or by the label that a screen reader gets; one of our own elements needs `.id(..)` and then `.test_support()` for that. The test platform measures text without the real font, so do not check exact widths.

`GPUI_LEAK_DETECTION=1` makes a test fail when a closed window leaves something behind, as in CI. GPUI reads it while it is compiled: give such a build its own `CARGO_TARGET_DIR`, or GPUI is rebuilt at every change.

These tests show no picture. Look at every change in the app too, in a throwaway profile:

```bash
SHARER_CONFIG_DIR="$(mktemp -d)" cargo run --features desktop
```

Its captures still go to your pictures folder unless you choose another one in Settings.

The window opens at 1000 × 680 and gets no smaller than 640 × 460. Look at both sizes, in light and in dark. Under X11, `GPUI_X11_SCALE_FACTOR=1.5` shows another scale; unset `WAYLAND_DISPLAY` to get X11 in a Wayland session. On Linux, `--renderer software` draws without the graphics card.

## UI screenshots

Generate the README gallery from an existing full desktop binary built under the desired resource limits:

```bash
./docs/screenshots/generate.sh /absolute/path/to/ShareR
```

The generator needs Python 3, Xvfb, Openbox, xdotool, SQLite, ImageMagick (including `display` and `convert`), and Mesa's software Vulkan driver from `mesa-vulkan-drivers`. It freezes and hashes one full application binary, renders the primary views at 1000 × 680 logical pixels and 2x scale, and strips image metadata. A private X server, home directory, and temporary database contain only synthetic files and links. The region selection and the result preview come from an actual local-only region capture; no upload action is invoked. The pages and the sections of Settings are reached with keyboard shortcuts, Tab, and the arrow keys, so a changed layout does not break the script. It fails when a view shows nothing new. Runs preserve available diagnostic frames and application/window-manager logs beside the output, including when an interaction fails.

Without a binary argument, the script permits an automatic build only inside a cgroup v2 memory limit of at most 6 GiB. That build runs offline with the CI profile, one Cargo job, and ShareR optimization level 0. A supplied binary never triggers Cargo. Run the generator in a bounded, network-isolated validation environment; its proxy environment variables are only a fallback, not network isolation. Set `SHARER_SCREENSHOT_OUTPUT_DIR` to write the staged gallery to a scratch directory when the source checkout is read-only.

Regenerate the full set whenever a visible UI change lands, then inspect every image independently. A completed generator run establishes that files were produced, not that the design or interactions passed review.

Judge composition as well as containment: related fields need consistent label placement, aligned controls, and deliberate spacing. Readable controls can still form an incoherent layout. Frame a featured section with its heading and complete card whenever it fits; use overlapping views when scrolling is necessary. A composition failure blocks visual acceptance even when builds and interaction checks pass.

## Image fixtures

The EXIF and HDR fixtures come from [Google libultrahdr](https://github.com/google/libultrahdr) commit `7d51b4cfacb8187ab74c34189db6ebdb895962d8` under [CC BY 4.0](https://github.com/google/libultrahdr/blob/7d51b4cfacb8187ab74c34189db6ebdb895962d8/tests/data/LICENSE).

| Fixture                    | Upstream file                           | SHA-256                                                            |
| -------------------------- | --------------------------------------- | ------------------------------------------------------------------ |
| `minnie_sdr_with_exif.jpg` | `tests/data/minnie-320x240-yuv-icc.jpg` | `171bc422d337d8ba3bd3935cc489c0f755f83687ea7bb39337a7d407b657b08f` |
| `apple_gainmap_new.jpg`    | `tests/data/apple_gainmap_new.jpg`      | `492a94bd0636bcf15b3f560c68142a7783936c1597e78b0d0461d8be7fddc078` |

Tests verify that identifying metadata removal preserves SDR pixels, ICC profiles, HDR gain-map pixels and rendering XMP, and the sizes and offsets in JPEG MPF tables. Metadata-free inspection and owned PNG cleaning do not buffer the image. File and reader cleaning streams through a private temporary file. JPEG XML inspection is limited to a 64 KiB packet and 4096 XML nodes; MPF rewriting supports up to 32 images. Only parts that viewers are known to need are retained, so a new kind of segment or chunk is dropped until it is listed in `src/upload/metadata.rs`. EXIF is replaced by the orientation alone. XMP that describes a gain map among other things is written again with only the gain map, and whatever lies behind the picture is removed. That includes every other JPEG, in front of the gain map or behind it, together with its entry in the MPF table. An entry that leads to no image goes as well, and so does a second one for the same image. Only the one gain map of the picture stays. The picture has to speak of it, in XMP, as ISO 21496-1 wants it, or in its MPF table, and the gain map has to say that it is one or to be as long as the picture says. So a whole HDR photo behind the picture goes together with its gain map, also if the picture speaks of a gain map that it has lost: the search ends at the first image of another HDR photo, whatever its length is. An unknown word about the gain map, an unknown field, note or directory in the MPF table of a picture that keeps its gain map, a wrong gain-map length, the length of another image, padding, and a referenced second JPEG that would have to change itself lead to the question whether the file is uploaded with its metadata, before any byte has changed. They also cover every public resize quality and generated SDR PNG metadata. Do not replace a fixture without updating its provenance and checksum here.

`tests/fixtures/recording.mp4` is a recording of ShareR itself: two gray frames of 64 × 48 pixels from FFmpeg 6.1.1, and their cover. Its SHA-256 is `250f84a6269881a8f27c78597ed27e6250d1d5058fe3fd2376727c12cc36098f`.

`tests/fixtures/settings-0.1.3-init.json` has the settings that `ShareR --init https://uploads.example.test/upload` of version 0.1.3 stores in a new profile. `tests/fixtures/settings-0.1.0-upload-only.json` has the settings that version 0.1.0 stores if it uploads to that server and saves no captures.

## Uploaders

The public Custom uploader contract lives in [Custom uploaders](docs/custom-uploaders.md). Built-in providers each have their own implementation under `src/upload/providers/` and must not reuse credentials belonging to another provider.

Keep response bodies bounded, validate every returned link, and add parser tests using fake domains and fake credentials.

## Before you open a PR

Run the same checks the repository expects:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --features desktop --all-targets -- -D warnings
cargo clippy --features driver --all-targets -- -D warnings
cargo test --lib --bins --tests
cargo test --features driver --lib --bins --tests
cargo bench --bench memory
env -u WAYLAND_DISPLAY xvfb-run --auto-servernum bash -c 'openbox & cargo test --features driver --bin ShareR -- --ignored --skip managed_download_verifies_the_release_and_installs_a_working_encoder'
env -u WAYLAND_DISPLAY xvfb-run --auto-servernum cargo test --features driver --test clipboard_lifetime -- --ignored
python3 .github/scripts/check-notices.py
rulewright --llm
rulewright --strict
shfmt -d docs/screenshots/generate.sh
shellcheck docs/screenshots/generate.sh
actionlint
git ls-files -z -- '*.md' | xargs -0 prettier --no-config --no-editorconfig --ignore-path /dev/null --parser markdown --check
```

The two commands with `xvfb-run` are for Linux. They run the tests that need FFmpeg with libx264 or an X11 desktop with a window manager, on a display of their own. Without `env -u WAYLAND_DISPLAY`, the first would take a picture of your Wayland desktop instead, and the second would read and replace what you have copied. The one that they skip downloads an encoder from the internet: run it by its name after a change of `src/recording/ffmpeg/install.rs`. Neither do they run the test of a host that reads nothing for 40 seconds: run `cargo test --lib -- --ignored a_host_may_stop_reading` on Linux after a change of the timeouts of uploads or an update of reqwest.

The Markdown check uses an existing Prettier 3.8.3 installation, only tracked Markdown files, and no repository configuration or EditorConfig. It does not install packages or load plugins.

Keep LF line endings in Rust and shell files, as specified by `.gitattributes`. CRLF can produce false unused-dependency warnings in Rulewright and break shell scripts.

For UI changes, regenerate the screenshots and inspect every affected view at the default and minimum supported window sizes.

Use separate acceptance gates for layout, interaction, and state handling. Layout review must inspect actual renders at 100%, 150%, and 200%, including intermediate scroll positions: labels must fit, related controls must align, and scrollbars must have clear space beside content. Interaction review must exercise mouse and keyboard focus, popup selection, cancellation, and reopening. State review must verify saved settings and files after success, failure, and cancellation. Ask a reviewer who did not implement the view to judge the screenshots; a successful build or screenshot command does not pass the visual gate. Record the tested binary, fixtures, and any platform-specific gaps before publishing the gallery.

For the capture workspace, also inspect PNG and JPEG previews, unsupported formats, missing or oversized files, and a newer result arriving while an older preview is loading. Copy/open feedback must preserve the capture or upload outcome. A failed new attempt must clearly distinguish its error from the retained previous artifact, and cancellation must not look like failure. Check effective forced-proxy messaging and the no-output and missing-host readiness states. Stop recording and Cancel upload must remain reachable at the minimum window size. Turn **Show all options** on and off with unsaved edits and exact custom values, then Save, Discard, close, and reopen. History review must combine search, filters, sort order, pagination, and deletion; use fake deletion links to verify that their secret values cannot produce search matches. Include a large history with missing paths to measure event-loop responsiveness while the background worker looks at its files.

Record design, interaction, feature/state, and security verdicts separately, with unresolved issues and the evidence each reviewer actually inspected. Linux/Xvfb screenshots establish Linux layout evidence only. They do not establish native Windows or macOS behavior, screen-reader compatibility, working system capture permissions, or a passed security review. Keep those gaps explicit until their corresponding checks run.

Windows CI lints the code that only Windows compiles, and runs the complete headless and desktop test suites, including redirected CLI output, per-user startup registration in a disposable non-startup registry subtree, and single-instance coordination. It also runs the tests of the repaired `cap-primitives`, because the test of ShareR that saves on a network drive passes without a look where `\\localhost\C$` cannot be opened. For native UI checks, use an isolated `SHARER_CONFIG_DIR` and a local test uploader; do not change the user's login registration or upload their captures.

macOS CI lints and runs the headless and desktop suites on both Apple silicon and Intel runners. Its capture tests cover retained static frames and Retina coordinate calculations without requiring screen-recording permission. The plist checks include native `plutil` and `PlistBuddy` round trips. These checks do not replace a real Mac session: verify permissions, a recording of an unchanged desktop longer than five seconds, Retina and secondary-display selection, tray behavior, and an actual sign-in. Press the space bar in the picker for a region, and take a window: the file has its exact size, without a shadow. Press the shortcut again while the picker is open, and once that of a recording: each time the picker leaves at once, and no file is made. Point at the card with the result and take the pointer away: the card leaves two seconds later. Use a shortcut while ShareR is on another space, and once more over a program that fills the screen: the program keeps the keyboard, ShareR stays on its space, and the card with the result appears over the program. The startup switch currently checks the LaunchAgent file, not external `launchd` disable overrides.

Linux CI has an X11 desktop with openbox, and nothing for Wayland or for another window manager. It runs the tests in `src/app/native/linux/tests/screen.rs` once more on screens with other colors, for example with `xvfb-run --server-args '-screen 0 641x481x16'`. Under GNOME or KDE with X11, use a shortcut while another program is in front, and once more while ShareR is on another virtual desktop: the keyboard stays with the program, and ShareR stays where it was. In a tiled layout of Sway or another compositor with `wlr-screencopy`, take a region while ShareR has a tile: no other tile moves, and ShareR comes back in its own. Record a region there without a tray: the slip with the clock stays in a corner that is not recorded, and stops the recording.

A release repeats all of this before it builds its archives, and nothing is published when one of the checks fails.

Check first-run, replay/cancel, reset, long error messages, and all history deletion choices at 100%, 150%, and 200% scale. A screenshot of a clean default page is not enough: exercise the readout of the Capture page after successful upload, local-save failure, and upload failure, and verify that settings retain exact lifetimes and credentials.

Exercise History uploads against a local test server: success must update the original row without a duplicate, and failure or cancellation must preserve the original file and its result actions. Open the actual popup menus, including their conditional upload and deletion items; directly calling a handler does not test whether the popup dispatches its action and closes. Check keyboard focus through the setup, the menus, and the dialogs on an interactive desktop.
