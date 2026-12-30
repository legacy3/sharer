# ShareR

ShareR captures, records, and optionally uploads from one small desktop app. It handles screen regions, full displays, clipboard content, and ordinary files. Use one of the built-in hosts or your own server when you want public links.

## What you can do

**Capture what matters.** Drag an exact region, snap to a window, grab a full display, or record a region to animated WebP or MP4 with FFmpeg. The Capture page shows the latest result next to everything you can do with its file and its public link.

**Share almost anything.** Upload files, clipboard images, clipboard text, and copied files through the same workflow.

**Keep control.** ShareR starts with **Keep captures on this PC** selected: captures are saved in a folder of your choice, and nothing is uploaded unless you ask for it. You can also have every capture uploaded to a host or to your own server. Setup must finish before desktop capture actions can run. You can remove identifying image metadata, keep window titles out of uploads, and require a proxy when a direct upload is not acceptable.

**Stay out of the way.** ShareR lives in the system tray, responds to global shortcuts, and keeps old uploads in a small local history. Only one desktop instance runs per profile; launching ShareR again brings the existing window forward. Repeated `--background` launches leave it hidden. Headless commands such as `--history` are not blocked.

## Built to stay small

Low memory use is a core architecture constraint in ShareR. Files stream from disk, upload progress stays bounded, and history loads in pages. Closing the window to the tray releases the desktop UI unless unsaved settings or setup need to be preserved for reopening. The connection to the graphics driver stays open, so that the window returns at once. Region selection freezes every display once and shows that picture. A screenshot is cut out of that picture, and everything else is released as soon as the overlays are closed; the desktop is not captured a second time. The full brightness of an HDR display is kept beside the picture only if something on it is brighter than 80 nits, the white of standard displays. Generated captures and recordings move into the upload pipeline without copying their full buffers.

The window keeps only the chosen part of the frozen picture, reduced to what it can show: until the file can be read, or in place of a video until the next capture.

WebP recordings go frame by frame into [a temporary file](#data-and-backups), which is then saved or uploaded as a stream. A screen that stays the same makes the last frame longer. Of every other frame, ShareR encodes only the rectangle that changed, with up to four threads and at most half of the processors. Each RGBA frame is limited to 32 MiB (enough for 3840 × 2160). The selection turns red and says so when a region is larger, and stays open until it is smaller; you can also set **Size on Retina displays** to **Size on screen** on a Mac. The maximum file size is 1, 2, or 3 GiB (2 GiB by default); turn on **Show all options** under **Settings → Capture** to change it. The maximum stays below WebP's 32-bit container-size limit; a recording stops at the configured limit, saves or uploads its completed frames, and reports the stop reason. Maximum length and frame rate are separate settings. These limits bound capture and codec input, retained recording data, and output size; native codec scratch memory still depends on the frame dimensions. If a recording stays clearly below the chosen frame rate, the result says how fast it was. A smaller region is faster.

For smaller video files, choose **MP4** under **Settings → Capture → Recordings → Format**. ShareR checks its managed FFmpeg folder, the folder beside ShareR, `PATH`, and common macOS/Linux installation locations. If FFmpeg is missing when you start recording, choose **Download FFmpeg**, **Record as WebP**, or **Cancel**. The download installs a verified FFmpeg copy in ShareR's per-user application data folder, without administrator access or changes to `PATH`. It shows progress, can be canceled, and respects the proxy requirement. Choose **WebP** to go back to recordings without FFmpeg.

Of the copies in these places, ShareR uses the first one, even if that one does not work. Your own FFmpeg has to be version 5.1 or later with `libx264`. If MP4 recordings fail with a message about FFmpeg, replace that copy, move it out of these places, or put a working one beside ShareR, and record again. After a change of `PATH`, restart ShareR first. If the downloaded copy does not run any more, delete it: ShareR then takes the next one, or offers the download again. WebP recordings work without any of this.

| Platform | Downloaded copy                                                                             |
| -------- | ------------------------------------------------------------------------------------------- |
| Windows  | `%LOCALAPPDATA%\sharer\data\tools\ffmpeg\ffmpeg.exe`                                        |
| macOS    | `~/Library/Application Support/re.sharer/tools/ffmpeg/ffmpeg`                               |
| Linux    | `$XDG_DATA_HOME/sharer/tools/ffmpeg/ffmpeg`, or `~/.local/share/sharer/tools/ffmpeg/ffmpeg` |

Managed downloads use pinned FFmpeg 9.0.2 builds from Gyan on GitHub (Windows x64) and ffmpeg.martin-riedl.de (macOS and Linux, x64/ARM64). ShareR streams the archive to disk, checks its SHA-256 checksum, extracts only the encoder, and verifies H.264 encoding before publishing the executable. Failed or canceled downloads remove temporary files. Other platforms can use a manually installed FFmpeg with `libx264`.

MP4 records H.264 video without audio using fixed compression settings, in sRGB colors that are tagged as such. WebP remains the default and needs no additional installation. Both formats use the existing frame-rate, duration, size, save, and upload settings. MP4 uses a bounded frame queue, two encoder threads, up to four for the colors, no lookahead, and small MP4 fragments to keep memory independent of recording length. Slow encoding drops frames while using wallclock timestamps. MP4 reserves space for finalization near the configured file limit; oversized results are rejected. FFmpeg memory also depends on frame dimensions. Encoding failures appear on the Capture page.

> “A move from 64K to 640K felt like something that would last a great deal of time. Well, it didn't.”
>
> [Bill Gates, 1989](https://csclub.uwaterloo.ca/resources/tech-talks/1989-bill-gates-talk-on-microsoft/)

## Screenshots

Linux desktop with synthetic captures and links.

|                          Capture workspace                          |                                 Capture result                                 |
| :-----------------------------------------------------------------: | :----------------------------------------------------------------------------: |
| ![Capture workspace before a capture](docs/screenshots/capture.png) | ![Local capture preview and file actions](docs/screenshots/capture-result.png) |

|                                              Region selection                                              |                                    History                                    |
| :--------------------------------------------------------------------------------------------------------: | :---------------------------------------------------------------------------: |
| ![Region selection over the whole screen, with its size and a magnified view](docs/screenshots/region.png) | ![History with saved captures and sample links](docs/screenshots/history.png) |

|                               General settings                                |                                      Capture settings                                       |
| :---------------------------------------------------------------------------: | :-----------------------------------------------------------------------------------------: |
| ![General settings with the shortcuts](docs/screenshots/settings-general.png) | ![Capture settings with the places for new captures](docs/screenshots/settings-capture.png) |

|                                              Upload settings                                              |                                             Privacy settings                                             |
| :-------------------------------------------------------------------------------------------------------: | :------------------------------------------------------------------------------------------------------: |
| ![Hosts for public links with their size limits and link lifetimes](docs/screenshots/settings-upload.png) | ![Privacy settings with filenames, image metadata, and the proxy](docs/screenshots/settings-privacy.png) |

![First step of the setup, with captures kept on this PC](docs/screenshots/onboarding.png)

## Install

Download the archive for your platform from the [latest release](https://github.com/legacy3/sharer/releases/latest):

- `sharer-windows-x86_64.zip`
- `sharer-linux-x86_64.tar.gz`
- `sharer-linux-headless-x86_64.tar.gz`
- `sharer-macos-aarch64.tar.gz`
- `sharer-macos-x86_64.tar.gz`

Release archives include signed build provenance. Verify a downloaded archive with the [GitHub CLI](https://cli.github.com/):

```console
gh attestation verify sharer-windows-x86_64.zip --repo legacy3/sharer
```

### Windows

Extract `ShareR.exe` somewhere permanent and launch it. ShareR is not signed. If Windows says that it protected your PC, choose **More info → Run anyway**. Add that directory to your user `PATH` if you also want the CLI.

Or install from the Scoop bucket in this repository:

```powershell
scoop bucket add sharer https://github.com/legacy3/sharer
scoop install sharer/sharer
```

ShareR requires 64-bit Windows 10 version 1903 or newer. Screenshots and recordings also need a graphics driver with Direct3D feature level 11.0 or newer; uploading a file from the command line does not. Windows 10 draws a yellow frame around the display while it is captured, and Windows 11 can do the same. Before version 2004, Windows 10 cannot keep ShareR's own window out of a recording.

### macOS

Extract the archive and move `ShareR.app` to `/Applications`. Until release builds are signed, remove the download quarantine attribute and launch the app with:

```bash
xattr -dr com.apple.quarantine /Applications/ShareR.app
open /Applications/ShareR.app
```

You can instead try to open ShareR once, then approve it under **System Settings → Privacy & Security**. macOS asks after the setup whether ShareR may record the screen, which every capture needs. Allow it under **System Settings → Privacy & Security → Screen Recording**, then quit ShareR and start it again. Until then the Capture page says so and leads there. Release builds are not signed with an Apple certificate, so macOS may take an update for another app and ask again. If ShareR is already allowed in that list and still cannot capture, quit ShareR, remove it from the list with the minus button, start it again, and take a capture. macOS then asks once more: allow it, then quit ShareR and start it again.

ShareR currently requires macOS 14 or newer. The CLI lives inside the app bundle:

```console
/Applications/ShareR.app/Contents/MacOS/ShareR --history
```

### Linux

Extract the archive and install the binary somewhere on `PATH`:

```console
chmod +x ShareR
sudo install ShareR /usr/local/bin/ShareR
```

The desktop archive also has an entry for the application menu. With it your desktop knows the icon of ShareR, and a right-click on that icon offers the captures:

```console
sudo install -Dm644 sharer.desktop /usr/local/share/applications/sharer.desktop
sudo install -Dm644 sharer.png /usr/local/share/icons/hicolor/256x256/apps/sharer.png
```

The archive does not contain Ubuntu's native shared libraries. A normal desktop installation already has many of them. Install any missing runtime packages with:

```bash
sudo apt install ca-certificates libasound2t64 libayatana-appindicator3-1 libegl1 libgbm1 libgtk-3-0t64 libvulkan1 libxcb1 libxkbcommon0 libxkbcommon-x11-0 mesa-vulkan-drivers
```

On Wayland, `xdg-desktop-portal` and the backend for your desktop are needed as well, unless the compositor hands out its displays itself, as Sway and Hyprland do. A desktop installation brings them along.

The headless archive has no graphical dependencies. Both need the root certificates of the system for uploads; minimal installations and containers can lack `ca-certificates`.

## Set it up

On first start, ShareR asks where captures should go. **Keep captures on this PC** is selected: captures are saved in your capture folder, and nothing is uploaded unless you ask for it. **Upload every capture** shows the hosts with their link lifetimes and size limits, and **More hosts, and your own server** opens the rest of the list. Public hosts create public links and enforce their own retention policies. The second step shows the shortcut for your first capture and lets you choose the host for the **Upload** button, the sound, and the start at login. Existing completed configurations keep their saved preferences when upgrading.

Run setup again from **Settings → General → About**; it starts from your current settings, lists what changes, and saves nothing until you confirm. **Reset settings…** shows the defaults and everything they change before you confirm. It keeps your hosts and keys, the capture folder, history, and local files. Both ask you to save or discard unsaved changes first.

img.fish, Catbox, and Litterbox work without an account or key. img.fish takes only images, videos, and sound, up to 95 MB, so text and other files need another host. It does not say how long it keeps a file, but you get a link that deletes it. Litterbox keeps files for 1 hour, 12 hours, 1 day, or 3 days; this never changes the separate lifetime for your own server. Many uploads to Litterbox failed in December 2026. Imgur needs a client ID, Pixeldrain an API key, and s-ul an account key. Every deletion link of s-ul contains this key, so keep these links to yourself, also in the output of `--history`: whoever has one can upload to your account. Imgur uploads are anonymous to the host, but it gives out no new client IDs, so you can only use it if you already have one. Uguu was shut down by its operator, and the public transfer.sh service is unavailable; vgy.me was removed from the selection because its API could not be verified. If you used one of them, its settings and credentials remain intact, but uploads require choosing another host explicitly. See [Provider limits and research](docs/upload-providers.md) for current limits, sources, and verification details. **Your own server** accepts your own endpoint and one optional request header. The exact request and response format is documented in [Custom uploaders](docs/custom-uploaders.md).

Captures are saved by default under your Pictures directory in `ShareR/YYYY-MM`. Change the capture folder, or turn off **Save on this PC** when every capture is uploaded, under **Settings → Capture**.

## Settings worth knowing

**Show all options.** Settings starts with the choices most people need. The **Show all options** switch below the list of sections adds recording limits and the size of screenshots on Retina displays. ShareR remembers the switch right away, and unsaved changes stay as they are. Everything else applies after **Save changes**; **Discard** goes back to the saved settings. An option that is not shown keeps its value: Settings names the value and offers **Change…**.

**Privacy.** **Remove image metadata** applies to files and clipboard images, not to generated screenshots. It detects JPEG, PNG, WebP, and GIF from their bytes, including renamed files, without recompressing the image. It removes EXIF, XMP, IPTC, Content Credentials, comments, PNG text, notes that cameras and programs keep in parts of their own, and whatever lies behind the picture in the file, such as the film of a motion photo or a preview picture. What viewers need to show the picture as it was taken stays: color profiles, how a photo has to be turned, and the gain map of an HDR photo. Other photos and videos, such as HEIC, TIFF, JPEG XR, or MOV, and SVG drawings cannot be cleaned, and neither can an image that is damaged or built in an unusual way: ShareR asks before it uploads them, and the command line refuses. Its own recordings hold nothing of that kind and need no question, unless the file was changed or replaced. File and reader uploads use a private temporary file when cleaning is needed, keeping memory bounded and leaving the source unchanged. This does not cover what can be seen in the pixels. A capture is named after the window that fills it. If none does, it is called `screenshot`, or `recording`. That title stays on your computer: hosts get `screenshot.png` or `recording.mp4` unless you turn on **Use the window title in uploads**. Files that you choose yourself keep their names. img.fish shows the name to everybody with the link, so it only gets `file` with the extension, such as `file.png`, whatever the file is called. Under **Capture filenames**, random words, random characters, or a name of your own replace the title of new captures everywhere. Hosts get such a name without the number that a second file with it has on your computer, and a neutral name for an older capture that may still be named after a window.

**What ShareR contacts.** The desktop app talks to three places. Uploads go to the host you choose. When ShareR starts, it asks GitHub for the version number of the latest release; it sends its own version, and no captures or filenames. It does not ask before the first setup is finished. Turn off **Check for updates when ShareR starts** under **Settings → Privacy** to stop that, and use **Check now** under **Settings → General → About** when you want to know. The third is the source of FFmpeg, only if you choose **Download FFmpeg**. All of them go through a local proxy if there is one, as described below. There are no accounts, no usage statistics, and no error reports.

**Proxy routing.** **Only upload through a local proxy** blocks uploads when no local SOCKS5 proxy responds on `127.0.0.1:9050` or `127.0.0.1:9150`, without a direct fallback. ShareR checks the SOCKS5 greeting, not whether the proxy uses Tor or provides anonymity. Use a proxy you trust; ShareR does not start or manage it. A detected proxy is also preferred when the requirement is off. Every upload goes through it, also one to your own server on this computer or in your network. `localhost` is then the computer at the other end of the proxy, and a proxy can refuse such addresses, as Tor does. Close the proxy to reach that server directly. If there is none, ShareR uses the one that `HTTPS_PROXY` names, or the HTTP proxy in the settings of Windows or macOS. It does not use a SOCKS proxy from these settings, and connects directly instead. 
`--require-proxy` requires a proxy for the whole session, even if the saved setting is off; the Capture page and Settings show when it applies.

**Retina output.** With **Show all options** on, **Size on Retina displays** saves full-display screenshots on macOS at full resolution or at their size on screen, with a Fast, Balanced, or Sharp downscaling quality. Interactive region screenshots use the macOS system picker and currently keep native pixels regardless of these preferences. Press the space bar there to choose a window instead of a region; the picture then has the window without its shadow. The macOS picker shows the live desktop, so both are captured at the moment of the choice. On Windows and Linux, the overlay of ShareR shows the moment in which the desktop was frozen, and the file shows the same moment. Region recordings support logical size through ScreenCaptureKit's scaling; their selector currently presents the primary display.

**HDR output.** Windows HDR displays are detected automatically. There, a screenshot with anything brighter than 80 nits is saved as an Ultra HDR JPEG. White is usually brighter than that on such a display, so this includes most ordinary windows. In an HDR viewer they look like the windows around them, and light that was twice as bright as white on your display is twice as bright as white there. Everything else is saved as a PNG that is exact for all sRGB colors. Colors outside of sRGB become the nearest sRGB color in both. Chrome, Edge, and Android 14 or newer show that full brightness on an HDR display. Many other programs, which may include Windows Photos, show the standard version that every such JPEG contains, and a chat or a website that converts pictures may keep only this one. Ordinary windows look almost as they do on the display in it, and only the brightest tones are compressed. If most of the picture is brighter than white, such as a bright sky, more tones make room for it, so that it keeps its detail. **Convert HDR screenshots to SDR** always saves that standard version, as a PNG. Only the settings on Windows have this switch, because only there does ShareR read the brightness of HDR. Recordings always show it, because neither of their formats holds HDR. HDR files hold between 8 and 8192 pixels on each side. If a screenshot is smaller or larger, or its HDR file cannot be written for another reason, it is saved as the standard version, and ShareR says so. Screenshot processing may temporarily use memory proportional to the source display, selected region, resize filter, and encoded output, then releases those working buffers when capture processing completes.

**After a capture.** **Copy the image** puts every new screenshot on the clipboard, ready to paste into a document or a message. If its upload copies a link, the link takes its place when the upload finishes. Recordings are not copied. The clipboard takes the standard version of an HDR screenshot; **Copy file** in the menu keeps the HDR. Copying is on by default and can be turned off under **Settings → Capture**.

**After an upload.** **Copy the link** puts the public link on the clipboard, and the Capture page reports whether copying succeeded. **Play a sound** plays a short chime after a successful upload; local saves and failed uploads are silent. Both are on by default and can be turned off under **Settings → General**.

On Linux, ShareR keeps copied links, images, and files available while the app remains running, including when its window is hidden in the tray. Keeping clipboard contents after ShareR exits depends on the desktop's clipboard manager.

**Start at login.** Adds a per-user startup entry for this copy of ShareR with `--background`. It starts hidden in the system tray, with shortcuts ready; no window opens at login. If you move the app, enable the setting again from its new location. While another copy of ShareR starts at login, the setting names its folder, and turning it on replaces that entry. On Windows, ShareR only manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and respects the disabled state in Windows Startup settings. Linux uses `$XDG_CONFIG_HOME/autostart` when set, otherwise `~/.config/autostart`; macOS uses a per-user LaunchAgent. On a desktop without a tray, the window opens at login instead.

On macOS, the startup switch checks the LaunchAgent file. A separate `launchd` disable override can still prevent login startup and is not reflected by the switch.

**Link lifetime.** **Ask the server to delete after** applies to your own server: **Never**, 1 hour, 1 day, 1 week, or a time of your own up to one week. **Never** sends no lifetime at all (CLI: `--time 0`); the server may still impose its own retention policy. A time of your own keeps its exact seconds when you edit other settings or run setup again. Public hosts enforce their own retention policies; Litterbox offers the times described above.

**Find a previous capture.** History searches filenames, public links, and local paths. Deletion links are never searched. Combine a search with **All**, **Not uploaded**, or **Uploaded**, and sort by date, name, size, or link expiration. The order by size follows the size that was recorded, also if the file was changed since then. **Not uploaded** means that the entry has no public link; it does not guarantee that the local file still exists. **List** shows the details of each entry, **Grid** larger pictures. A page shows 25 entries.

**History actions.** Click an entry to see its actions, or right-click it for the same commands in a menu. You can copy or open its public link, copy or open its file, show the file in its folder, copy its path, copy the deletion link, or open the host's deletion page. **Remove from history…** removes the entry and keeps the file; **Delete local file…** deletes the file, and its entry as well if it was never uploaded. An entry that knows a link stays. ShareR asks before it deletes, removes, or opens a deletion page, and names the target and the consequence. Opening a deletion page may remove the uploaded copy immediately. img.fish does that, and shows only a short technical answer. Deleting a local file bypasses the Recycle Bin or Trash. Quitting with unsaved settings also asks before discarding them.

**Cancel, close, and quit.** Closing the window to the tray lets an upload or a recording go on. The first time, ShareR says that it keeps running and offers to quit. Quit with `Control+Q` on Linux or `Command+Q` on a Mac, from the tray menu, or with **Settings → General → Quit ShareR**. Windows has no key for it. Quitting during an upload asks whether to quit when it is done or right away, and quitting during a recording offers to stop and save it first. When you sign out or shut down the computer during a recording, ShareR saves it without asking, and uploads nothing any more. If a slow drive needs more time than the system gives, ShareR saves the recording the next time it starts. If you quit while a file is being saved, ShareR waits until it is complete, also if a network drive does not answer. Canceling works at once until the host has the whole file. After that ShareR waits for the host's answer, because the file may be public and only the answer has the link that deletes it; the result then says **Uploaded**, and the link is not copied. If you stop waiting, if the answer never comes, or if a gateway in front of the host gives up on it, the entry says **May be public**. ShareR gives up on a host only after a minute in which it can neither send nor receive anything, so large files can take as long as they need. It cannot see what the system or a proxy has taken and not sent yet. On a very slow line, or behind a slow proxy, the end of a file can need more than that minute, and then the entry says **May be public** as well.

**Upload a saved capture.** For an entry that is not uploaded, choose **Upload to _host_**. This uses your saved upload and privacy settings without changing the original file. Unsaved changes in Settings do not hold it back. If you change the host while ShareR still waits for a slow drive, nothing is uploaded until you start it again. The same goes for a file that another program has changed since ShareR showed it: you see the new picture first, and the next **Upload to _host_** sends it. A successful upload updates the existing entry; a failed or canceled upload keeps the file available for another attempt. If the entry was changed or removed during the upload, ShareR saves a new entry instead so the returned links are not lost.

**While a recording runs.** An orange line around the region shows what is recorded, and the icon in the tray has a red light. The line lets every click through and is never in the recording. Linux and Windows 10 before version 2004 cannot leave the windows of a program out of a recording, so there the line is missing on a side where the region ends at the edge of the display. For a few seconds the lower right corner of the screen also says how to stop. If Linux would record that corner, another one does. The window comes back only if it does not lie over the region, and otherwise as soon as the recording has ended. The Capture page then shows the region in a dimmed still picture, its size, the time that has passed, and the limit. Stop it from the tray menu, which offers **Stop recording** in the meantime, with its shortcut, or on the Capture page. If there is neither a tray nor a shortcut, as on many small Wayland desktops, the notification stays in its corner until the end, with **Stop recording** and the time that has passed. The window comes back at once only if no corner is free, or if you have turned notifications off. On Windows and macOS, ShareR asks the system to leave its window out of the recording, even if you open it over the region. Windows 10 before version 2004 cannot do that. On a Mac, ShareR leaves the sleep settings alone: if the display goes to sleep during a long recording, the recording can end there, and keeps everything up to that point.

**Several displays.** A full-screen capture takes the display on which you work: the one with the mouse pointer. The empty Capture page lights it up while the pointer is on **Full screen**. No program on Wayland knows where the pointer is, so it is the main display there.

**The mouse pointer.** Recordings show it, so that others can follow what you do; turn it off with **Settings → Capture → Show the mouse pointer**. Full-screen screenshots show it too, and region screenshots leave it out. There are two exceptions. On GNOME and KDE with Wayland, the desktop itself takes a full-screen screenshot and decides about the pointer. Windows 10 before version 2004 cannot leave it out of any capture.

**Latest capture.** The Capture page keeps the latest result in view, with its actions for the file, the public link, and the deletion link. **Copy image** copies the picture itself, to paste it into another app; **Copy link** copies its public link. **Copy file** in the menu copies the local file, and is the main button for recordings and other files. On macOS and Wayland you can also drag the file into another program, from here or from History. A file manager on Wayland may move it then; **Copy file** leaves the original in its place. **Upload to _host_** sends a saved file with the saved settings, **Try again** repeats a failed upload, and **Upload again** replaces a link that has expired. Copying or opening a capture does not replace the message about its capture or upload. If a local file survives a failed or canceled upload, its actions remain available. Canceling is shown separately from failing, and a file that could not be saved stays visible as a problem even when its upload succeeds. If a capture or upload fails or is canceled before it produces anything new, the previous capture remains available, with the outcome of the new attempt shown separately. Canceling a region selection leaves the latest capture unchanged.

**No capture is lost.** If the capture folder takes no file, for example because the drive is full or away, ShareR saves the capture in its default folder instead and says why. A network drive can also give no answer at all, as an NFS share often does while its server is away. ShareR then waits for the drive, and a capture that is only in memory is lost if ShareR or the computer is stopped before the drive answers. If yours is often away, choose a capture folder on the computer itself. Mount a drive before you capture: if the empty folder in its place can be written to, captures land there, and you cannot see them while the drive is mounted. With **Save on this PC** turned off, a capture is saved there only if its upload fails or is canceled. An interrupted [`ShareR --screenshot`](#cli) cannot do that any more. If no folder takes it, the capture stays in memory: free up space or choose another folder, then select **Try again** below the picture. That uploads it only if it was to be uploaded when you took it, and only to the same host. If its upload has worked, or if you canceled it, ShareR only saves it. If ShareR tries again by itself, it also only saves the capture, because the host may have it already; upload it from the Capture page or from History then. If the host had the whole file but its answer never came, the saved capture says **May be public**. So does one whose upload has worked, and its link has an entry of its own in History. Quitting asks before it discards such a capture. If you sign out or shut down the computer instead, ShareR tries once more to save it. A finished recording is in a file already, so quitting keeps it, and ShareR saves it the next time it starts. If ShareR stops in the middle of a recording, the next start saves everything up to about a second before that. If that start is for a capture whose upload fails or is canceled, ShareR saves the recording after the next capture, or when you select **Try again**. If the whole computer stops, for example because of a power cut, the last half minute or so can be missing as well, and a short recording can be lost: the system writes files to the drive with a delay. If the window cannot open, ShareR keeps running and tries to save the capture whenever you open it again. A recording that can no longer be written, because the screen is gone or the drive with its folder [`Unsaved`](#data-and-backups) is full, ends early and keeps everything up to that point. The result says why, and where that folder is. A full drive with btrfs can refuse even the last few bytes that complete the file. ShareR then says so, and saves the recording the next time it starts, if there is room again.

The local preview supports PNG, JPEG, WebP, and GIF, including their EXIF orientation. An animation shows its first frame. So does an MP4 recording: ShareR keeps a still picture of the first frame at the end of the file, in a box that players skip. A recording from an older version, one that was cut off, or one from another program has none. Both kinds of recordings have a button in the middle that plays the file in its default app and says how long it takes. Other videos and formats show a file summary instead. Preview loading runs off the UI thread and accepts regular files up to 96 MiB, dimensions up to 32,768 pixels on either side, at most 50,331,648 pixels, and at most 144 MiB of decoded image data. That is enough for a capture of an 8K display and for a photo of 48 megapixels. For a larger picture ShareR shows its dimensions and its file size instead. ShareR retains a preview no larger than 2560 × 1600, and smaller copies of it so that it stays sharp in a small window. If you change a capture in another program, for example to crop it, the Capture page and History show it as it is now, with its new dimensions and file size, when you come back to ShareR. A preview failure does not remove the file or its available actions.

Opening a deletion page may remove the uploaded copy, not the local file. If you remove an entry from history while the Capture page shows it, its deletion link stays there, with a warning that it is not saved anywhere else.

**While you work in another program.** A shortcut leaves you there: if the window of ShareR is open behind other programs, it goes back to its place after the capture, and the keyboard stays with the program that had it. On another virtual desktop it stays there. ShareR shows the result of a capture or an upload for a few seconds in the lower right corner of the screen, with buttons to copy, open, or upload it. **Copy image** there leaves the keyboard with your program, so you can paste right away. A failure stays there until you have seen it, with the step that helps, such as **Try again** or **Change folder…**. The same place says what to wait for when a shortcut comes too early, and which shortcuts do not work after a hidden start. The window opens by itself only when ShareR has to ask you something. Turn these notifications off with **Settings → General → Show a notification after a capture**. They stay out of your captures. On Linux, one that appears during a recording goes into a corner that is not recorded; if there is none, it can be in the recording. Only the one about the recording itself never is. Without them, a failure opens the window. GNOME on Wayland has no place for them either, so it is the same there.

**Tray icon click.** On Windows and macOS, a click captures a region by default. Change or turn off that action under **Settings → General**. A double-click shows ShareR, and a right-click opens the tray menu. On Linux, the icon only opens the tray menu.

**Text size and contrast.** ShareR follows the text size and the contrast themes of Windows, **Increase contrast** on macOS, and the large text and high contrast settings of Linux desktops. It changes at once, or when its window becomes active again. Text grows up to 150%, and the smallest size of a new window grows with it. The rulers and the overlay for a region keep their size. On X11 the resolution for text already enlarges the whole interface, without this limit.

## Default shortcuts

| Action              | Windows and Linux           | macOS             |
| ------------------- | --------------------------- | ----------------- |
| Capture region      | `Control+PrintScreen`       | `Command+Shift+2` |
| Record region       | `Control+Shift+PrintScreen` | `Command+Shift+7` |
| Capture full screen | `PrintScreen`               | `Command+Shift+1` |
| Upload clipboard    | None                        | None              |

Every shortcut can be changed under **Settings → General**. Upload the clipboard from the app or the tray menu, or give it a shortcut of its own. A copied text can be anything, also a password, so ShareR shows it, or the beginning of a long one, together with the host, and uploads it only after you agree. If the upload settings change while the question is open, nothing is uploaded until you start it again. Images and files go out at once, and so does everything that `ShareR --clipboard` uploads on the command line.

Windows 11 opens its Snipping Tool with the Print screen key by default, and then ShareR does not get `PrintScreen`. ShareR says so on the Capture page and in Settings, and leads to **Settings → Accessibility → Keyboard** in Windows, where **Use the Print screen key to open screen capture** can be turned off. If it is off already, another program has the key, and ShareR asks for another one.

On Wayland, no program hears the keys that are meant for another one. ShareR shows a command for each action under **Settings → General** there. Add them as shortcuts of your own in the keyboard settings of your desktop:

```console
ShareR --start region
ShareR --start screen
ShareR --start recording
ShareR --start clipboard
```

Each one does the same as its shortcut in the running app, and starts ShareR first if necessary. `--start recording` also stops the recording that runs. The settings of the app decide how it uploads, so ShareR refuses `--start` together with options for one upload, such as `--time` or `--no-copy`. The commands work on every platform.

## CLI

The desktop and headless builds use the same command-line interface:

```console
# Configure an uploader
ShareR --init https://uploads.example/upload
ShareR --init imgur --credential YOUR_CLIENT_ID

# Upload a file for one hour
ShareR document.pdf --time 3600

# Upload clipboard contents
ShareR --clipboard --time 86400

# Capture the display with the mouse pointer and upload it
ShareR --screenshot

# Require a local SOCKS5 proxy and refuse a direct upload
ShareR capture.png --require-proxy

# Require a proxy for every upload and the update check in this desktop session
ShareR --require-proxy

# Browse history
ShareR --history
ShareR --history --history-limit 5 --json

# Draw the desktop app on the CPU with Mesa's software driver (Linux only)
ShareR --renderer software
```

A command that uploads does so at once, and everybody with the link can open the file. Until you choose a host, it is img.fish, which needs no account, takes only images, videos, and sound, and does not say how long it keeps them. `--init` chooses another one for good, `--uploader` or `--uploader-url` for one upload. The desktop app uploads every capture only after you have agreed to that.

Before you have finished the setup of the desktop app, `--init` takes its place: the app opens without it, saves captures on this computer, and uploads one only when you ask for it. You can turn on **Upload every capture** in its settings. After the setup, `--init` changes only the host and keeps your other choices.

`--init` of version 0.1.3 also turned on uploads of every capture. If nothing else was ever saved in such a profile, the app shows its setup once after the upgrade, and running `--init` again turns these uploads off. If version 0.2.0 has saved settings there since, ShareR cannot tell them from your own choice, so look whether **Upload every capture** is on.

Version 0.1.0 uploaded every capture without a setting for it. Newer versions do that only after you have agreed. If you had turned off local copies there, ShareR saves captures on this computer after the upgrade and shows its setup once. You can choose uploads again in it.

A running desktop app shows a host that was configured with `--init` after its next start. Until then it goes on with its own. Saving other settings there keeps the new host, even if you have typed an address or a key for a host that is not chosen. Choosing another host there or changing the chosen one replaces it, and so does turning on uploads of every capture, because they go only to the host that you saw. A new key for that same host stays.

Successful uploads print the complete public URL using standard URL encoding. They copy it as well, unless you add `--no-copy`. If that fails, for example on a server without a desktop, ShareR says so, and the command still succeeds. If the upload of a screenshot fails, the screenshot stays on this computer, and the error says where it is. If you interrupt `ShareR --screenshot` during the upload instead, for example with `Control+C`, it ends at once: with **Save on this PC** turned off the screenshot is lost, even if the host has already received it. Leave that setting on for scripts that can be interrupted. History and status displays escape control and bidirectional formatting characters and shorten very long fields. Use `--history --json` for complete original values; copy and open actions use the original links and paths.

Windows CLI output remains available to pipes and redirected files, including `ShareR --history --json > history.json`.

The desktop draws with Vulkan or OpenGL on Linux, Direct3D 11 on Windows, and Metal on macOS. The default, `--renderer auto`, uses the best driver that is available. `--renderer gpu` makes the same choice, but reports when only a software renderer was found. On Linux, `--renderer software` draws on the CPU with Mesa's software driver from `mesa-vulkan-drivers`; use it if the graphics driver is missing or misbehaves. If no driver works at all, `--renderer auto` starts once more with this one by itself. It then repeats an action of `--start` that has not happened yet. It never reads the clipboard again, because something else can be there by now: if ShareR was about to ask you about what you copied, start that upload again. Windows and macOS have no separate software renderer: ShareR starts normally there and reports that the graphics driver was used.

Windows region screenshots and recordings use Windows Graphics Capture, like full-screen screenshots, rather than the GDI screen-capture path. A recording keeps one capture open from beginning to end.

`--require-proxy` also applies with `--background`. In a desktop session, changing the saved proxy setting cannot relax the command-line requirement. If ShareR is already running, quit it before relaunching with this flag; the second launch fails rather than silently using the existing session's routing. The flag does not change the saved setting. The older `--require-tor` and `--tor` flags remain aliases with the same proxy-only guarantee.

Run `ShareR --help` for every option.

## Platform support

| Platform    | Capture                                               | Recording |
| ----------- | ----------------------------------------------------- | --------- |
| Windows 10+ | Regions, windows, and full displays                   | Regions   |
| macOS 14+   | Regions, windows, and full displays with Retina input | Regions   |
| Linux       | Regions, windows on X11, and full displays            | See below |

On Linux, X11 supports everything. On Wayland it depends on the compositor:

| Wayland compositor                                      | Capture                   | Recording |
| ------------------------------------------------------- | ------------------------- | --------- |
| With `wlr-screencopy`, such as Sway, Hyprland, or labwc | Without a question        | Regions   |
| Others with a screenshot portal, such as GNOME and KDE  | The desktop may ask first | None      |

On Wayland, no program can hide its window or put it back in its old place. While you take a screenshot, the window of ShareR therefore stays where it is and is empty, so that you capture what is behind it. In a tiled layout, or if the desktop draws the frame of the window, the empty tile or frame is in the picture. During a recording the window stays empty in the same way if you work in another program. It comes back at the end, or earlier if you start ShareR again, choose “Show ShareR” in the tray menu or the notification, or press a key in the empty window. If you start the recording from the window, the window closes, and the desktop decides where it opens again.

Global shortcuts need the commands from [Default shortcuts](#default-shortcuts) on every Wayland desktop. GNOME shows no tray icons without an extension. ShareR notices that: closing the window quits it there, and Settings leaves out what needs a tray.

## Data and backups

Settings and upload history live in `sharer.sqlite3`. A recording stays in the folder `Unsaved` until it is saved or uploaded. That folder can take several gigabytes and empties itself, so leave it out of a backup. If ShareR cannot write there, it records into a temporary file, which is lost if the computer stops before the recording is saved. A recording that is both saved and uploaded takes its space twice until the upload is over. That way, no change to the saved file can reach the host. If the capture folder has no room for that, the recording gets there when the upload is over.

| Platform | Directory of `sharer.sqlite3`                    | Directory of `Unsaved`       |
| -------- | ------------------------------------------------ | ---------------------------- |
| Windows  | `%APPDATA%\sharer\config`                        | `%LOCALAPPDATA%\sharer\data` |
| macOS    | `~/Library/Application Support/re.sharer`        | The same                     |
| Linux    | `$XDG_CONFIG_HOME/sharer`, or `~/.config/sharer` | The same                     |

Close ShareR before copying the database. It contains settings, capture history, local file paths, and sensitive deletion URLs. Local captures are stored separately under the configured capture directory, which defaults to `Pictures/ShareR`.

Make such a copy before you go back to an older version. When an older version saves its settings, it drops all that it does not know, and those start with their defaults after the next upgrade. Look then at **Check for updates when ShareR starts**, and at **Delete after** if you use Litterbox. Version 0.2.0 and older ones do not know img.fish, and cannot read any settings while it is the host: choose another one before you go back.

If the database or the settings in it are damaged, ShareR says so at the start and offers to begin with default settings. It keeps the damaged file next to the new one, and never touches your captures.

Set `SHARER_CONFIG_DIR` to keep all of this in a custom directory, for example on a USB stick or in a test profile. The directory is created when missing. On Linux and macOS, the whole directory can also be a symbolic link to another place. Do not link only `sharer.sqlite3` there: SQLite keeps more files beside it, and ShareR refuses a database that is outside of its directory. The desktop app needs a file system with Unix sockets and private file permissions on these two systems for all of its features. FAT and exFAT, which many USB sticks use, have neither: a second start and [`ShareR --start`](#default-shortcuts) cannot reach a running ShareR there, and other users of the computer may be able to read the settings and the history.

## Contributing

Want to fix something or disagree with how it works? Good. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

ShareR is available under the [MIT License](LICENSE). The interface of the desktop app is built with [GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://github.com/longbridge/gpui-kit), under the Apache License 2.0, and uses [Lucide](https://lucide.dev) icons, under the ISC License. Their notices are in `THIRD-PARTY-NOTICES.txt` and `LUCIDE-LICENSE.txt`.

The desktop app embeds cuts of [Archivo](https://github.com/Omnibus-Type/Archivo), distributed under the SIL Open Font License 1.1. Release archives include its license as `ARCHIVO-OFL.txt`.
