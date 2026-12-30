#!/usr/bin/env bash
set -euo pipefail

project_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
output_dir="${SHARER_SCREENSHOT_OUTPUT_DIR:-$project_root/docs/screenshots}"
binary="${1:-}"

if [[ "$#" -gt 1 ]]; then
	echo "usage: $0 [existing-desktop-binary]" >&2
	exit 1
fi

for command_name in convert display identify import mogrify openbox python3 sha256sum sqlite3 timeout Xvfb xdotool; do
	if ! command -v "$command_name" >/dev/null 2>&1; then
		echo "missing required command: $command_name" >&2
		exit 1
	fi
done

if [[ -z "$binary" ]]; then
	if ! command -v cargo >/dev/null 2>&1; then
		echo "missing required command: cargo (or pass an existing desktop binary)" >&2
		exit 1
	fi
	# One compiler job is not a memory cap. Do not start an automatic build on
	# an unbounded workstation; a supplied binary never triggers Cargo.
	build_memory_limit=""
	if [[ -r /sys/fs/cgroup/memory.max ]]; then
		build_memory_limit="$(</sys/fs/cgroup/memory.max)"
	fi
	if [[ ! "$build_memory_limit" =~ ^[1-9][0-9]{0,9}$ ]] || ((10#$build_memory_limit > 6442450944)); then
		echo "automatic build requires a cgroup v2 memory cap of at most 6 GiB; pass a prebuilt desktop binary instead" >&2
		exit 1
	fi
	CARGO_INCREMENTAL=0 cargo build --manifest-path "$project_root/Cargo.toml" \
		--offline --locked --profile ci --jobs 1 --config profile.ci.package.sharer.opt-level=0 \
		--features desktop --bin ShareR
	binary="${CARGO_TARGET_DIR:-$project_root/target}/ci/ShareR"
fi
if [[ ! -x "$binary" ]]; then
	echo "desktop binary is not executable: $binary" >&2
	exit 1
fi

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/sharer-screenshots.XXXXXX")"
gallery_dir="$work_dir/gallery"
app_pid=""
xvfb_pid=""
wm_pid=""
tray_pid=""
fixture_pid=""
latest_view=""

# The default window at 200%, on a screen that still has room around it.
scale=2
window_width=$((1000 * scale))
window_height=$((680 * scale))
screen_width=2200
screen_height=1500

stop_process() {
	local process_id="$1"
	local signal
	for signal in TERM KILL; do
		kill -s "$signal" "$process_id" 2>/dev/null || true
		for _ in {1..20}; do
			if ! kill -0 "$process_id" 2>/dev/null; then
				wait "$process_id" 2>/dev/null || true
				return 0
			fi
			sleep 0.1
		done
	done
	echo "script-owned process did not terminate: $process_id" >&2
	return 1
}

stop_app() {
	if [[ -n "$app_pid" ]]; then
		stop_process "$app_pid" || return 1
		app_pid=""
	fi
}

cleanup() {
	local status=$?
	local diagnostics_failed=0
	# Failures preserve genuine available diagnostics, with logs first. A strict
	# exporter may then reject missing images; never fabricate a successful frame.
	mkdir -p "$output_dir" || diagnostics_failed=1
	for log_name in sharer sharer-fresh xvfb fixture openbox; do
		if [[ -f "$work_dir/$log_name.log" ]]; then
			cp -- "$work_dir/$log_name.log" "$output_dir/diagnostic-$log_name.log" || diagnostics_failed=1
		else
			: >"$output_dir/diagnostic-$log_name.log" || diagnostics_failed=1
		fi
	done
	if [[ -f "$gallery_dir/capture.png" ]]; then
		cp -- "$gallery_dir/capture.png" "$output_dir/diagnostic-capture.png" || diagnostics_failed=1
	else
		diagnostics_failed=1
	fi
	if [[ -n "$latest_view" && -f "$gallery_dir/$latest_view" ]]; then
		cp -- "$gallery_dir/$latest_view" "$output_dir/diagnostic-latest.png" || diagnostics_failed=1
	else
		diagnostics_failed=1
	fi
	# Without a complete gallery, keep every picture that was taken so far.
	if ((status != 0)); then
		for picture in "$gallery_dir"/*.png; do
			if [[ -f "$picture" ]]; then
				cp -- "$picture" "$output_dir/diagnostic-${picture##*/}" || diagnostics_failed=1
			fi
		done
	fi
	if [[ -n "$xvfb_pid" ]] && kill -0 "$xvfb_pid" 2>/dev/null; then
		timeout --kill-after=1s 5s import -window root "$output_dir/diagnostic-root.png" 2>/dev/null || diagnostics_failed=1
		{
			timeout --kill-after=1s 3s xdotool getmouselocation --shell || true
			timeout --kill-after=1s 3s xdotool search --onlyvisible --name '.*' getwindowname %@ || true
			if [[ -n "${window_id:-}" ]]; then
				timeout --kill-after=1s 3s xdotool getwindowgeometry --shell "$window_id" || true
			fi
		} >"$output_dir/diagnostic-windows.txt" 2>&1 || diagnostics_failed=1
	else
		diagnostics_failed=1
	fi
	# A successful gallery must include every fixed diagnostic artifact declared
	# by the exporter. Empty process logs are valid; empty images/window data are not.
	if ((status == 0)); then
		if ((diagnostics_failed != 0)); then
			echo "failed to collect the required gallery diagnostic bundle" >&2
			status=1
		fi
		for diagnostic in capture.png latest.png root.png windows.txt; do
			if [[ ! -s "$output_dir/diagnostic-$diagnostic" ]]; then
				echo "missing required gallery diagnostic: $diagnostic" >&2
				status=1
			fi
		done
		for log_name in sharer sharer-fresh xvfb fixture openbox; do
			if [[ ! -f "$output_dir/diagnostic-$log_name.log" ]]; then
				echo "missing required gallery diagnostic log: $log_name" >&2
				status=1
			fi
		done
	fi
	stop_app || status=1
	for process_id in "$fixture_pid" "$tray_pid" "$wm_pid" "$xvfb_pid"; do
		if [[ -n "$process_id" ]]; then
			stop_process "$process_id" || status=1
		fi
	done
	rm -rf -- "$work_dir"
	exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Every image must come from the same full application, even if a developer
# rebuilds the source binary while this script is running.
source_hash="$(sha256sum <"$binary")"
source_hash="${source_hash%% *}"
cp -- "$binary" "$work_dir/ShareR"
chmod 500 "$work_dir/ShareR"
binary="$work_dir/ShareR"
frozen_hash="$(sha256sum <"$binary")"
frozen_hash="${frozen_hash%% *}"
if [[ "$frozen_hash" != "$source_hash" ]]; then
	echo "desktop binary changed while freezing it" >&2
	exit 1
fi
mkdir -p "$gallery_dir"

display_number=90
while [[ -e "/tmp/.X11-unix/X$display_number" || -e "/tmp/.X$display_number-lock" ]]; do
	display_number=$((display_number + 1))
done
export DISPLAY=":$display_number"
# The app prefers Wayland and would otherwise open on the developer's own session.
unset WAYLAND_DISPLAY WAYLAND_SOCKET
export XDG_SESSION_TYPE=x11
export GPUI_X11_SCALE_FACTOR="$scale"
# Nothing of the developer is read or changed. Without a session bus there is no file manager
# and no preference for dark or light either.
export HOME="$work_dir/home" TZ=UTC
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
export XDG_CACHE_HOME="$HOME/.cache" XDG_STATE_HOME="$HOME/.local/state"
export XDG_RUNTIME_DIR="$work_dir/run"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
mkdir -p "$HOME"
mkdir -m 700 "$XDG_RUNTIME_DIR"
# Draw with Mesa's software drivers everywhere: another GPU would change the pixels.
# A multilib system lists one Vulkan driver per architecture; the loader skips the wrong ones.
unset GPUI_DEVICE_ID
software_drivers="$(find /usr/share/vulkan/icd.d /etc/vulkan/icd.d -maxdepth 1 -name 'lvp_icd*.json' -printf '%p:' 2>/dev/null || true)"
if [[ -z "$software_drivers" ]]; then
	echo "missing Mesa's software Vulkan driver (Ubuntu package: mesa-vulkan-drivers)" >&2
	exit 1
fi
export LIBGL_ALWAYS_SOFTWARE=1
export VK_DRIVER_FILES="${software_drivers%:}" VK_ICD_FILENAMES="${software_drivers%:}"
# Defense in depth only: the caller's network isolation is the hard boundary.
# All capture actions below are local-only; no upload action is invoked.
export HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9
export http_proxy="$HTTP_PROXY" https_proxy="$HTTPS_PROXY" all_proxy="$ALL_PROXY"
export NO_PROXY="" no_proxy=""

# Keep a full framebuffer below X11's request limit when shared-memory IPC is
# unavailable in the sandbox. The app still fits at 200% scale.
Xvfb "$DISPLAY" -screen 0 "${screen_width}x${screen_height}x24" -nolisten tcp >"$work_dir/xvfb.log" 2>&1 &
xvfb_pid=$!
for _ in {1..50}; do
	if xdotool getmouselocation >/dev/null 2>&1; then
		break
	fi
	sleep 0.1
done
if ! xdotool getmouselocation >/dev/null 2>&1; then
	echo "Xvfb did not become ready" >&2
	exit 1
fi
# Match the window-manager/focus setup used by the full application QA harness.
# A bare X server does not establish the activation behavior of a desktop session.
# Copy the system defaults into this private session and remove only the WM's
# Print grabs, which would otherwise conflict with ShareR's default shortcuts.
python3 - "$work_dir/openbox.xml" <<'PY'
from pathlib import Path
import sys
import xml.etree.ElementTree as ET

source = Path('/etc/xdg/openbox/rc.xml')
if source.stat().st_size > 256 * 1024:
    raise RuntimeError('Unexpected oversized Openbox configuration')
root = ET.fromstring(source.read_bytes())
ET.register_namespace('', 'http://openbox.org/3.4/rc')
for parent in root.iter():
    for item in list(parent):
        if item.tag.rsplit('}', 1)[-1] == 'keybind' and 'Print' in item.get('key', ''):
            parent.remove(item)
Path(sys.argv[1]).write_bytes(ET.tostring(root, encoding='utf-8', xml_declaration=True))
PY
openbox --sm-disable --config-file "$work_dir/openbox.xml" >"$work_dir/openbox.log" 2>&1 &
wm_pid=$!
# xcap needs a primary output for the real region-capture path on Xvfb. Use the
# existing X11 libraries; minimal test images need not install the xrandr CLI.
python3 - <<'PY'
import ctypes
import ctypes.util
import os

xlib = ctypes.CDLL(ctypes.util.find_library('X11'))
randr = ctypes.CDLL(ctypes.util.find_library('Xrandr'))
xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
xlib.XOpenDisplay.restype = ctypes.c_void_p
xlib.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
xlib.XDefaultRootWindow.restype = ctypes.c_ulong
xlib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
xlib.XCloseDisplay.argtypes = [ctypes.c_void_p]

class Resources(ctypes.Structure):
    _fields_ = [('timestamp', ctypes.c_ulong), ('configTimestamp', ctypes.c_ulong),
                ('ncrtc', ctypes.c_int), ('crtcs', ctypes.POINTER(ctypes.c_ulong)),
                ('noutput', ctypes.c_int), ('outputs', ctypes.POINTER(ctypes.c_ulong)),
                ('nmode', ctypes.c_int), ('modes', ctypes.c_void_p)]

randr.XRRGetScreenResourcesCurrent.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
randr.XRRGetScreenResourcesCurrent.restype = ctypes.POINTER(Resources)
randr.XRRSetOutputPrimary.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong]
randr.XRRSetOutputPrimary.restype = None
randr.XRRFreeScreenResources.argtypes = [ctypes.POINTER(Resources)]
randr.XRRFreeScreenResources.restype = None
connection = xlib.XOpenDisplay(os.environ['DISPLAY'].encode())
if not connection:
    raise RuntimeError('Cannot connect to private X server')
resources = None
try:
    root = xlib.XDefaultRootWindow(connection)
    resources = randr.XRRGetScreenResourcesCurrent(connection, root)
    if not resources or resources.contents.noutput < 1:
        raise RuntimeError('Private X server has no display output')
    randr.XRRSetOutputPrimary(connection, root, resources.contents.outputs[0])
    xlib.XSync(connection, 0)
finally:
    if resources:
        randr.XRRFreeScreenResources(resources)
    xlib.XCloseDisplay(connection)
PY

# Most desktops have a tray, and the General settings say what the app does with it. ShareR
# recognizes a tray by the owner of this X11 selection, so nothing has to be drawn.
python3 - "$work_dir/tray-ready" <<'PY' &
import ctypes
import ctypes.util
import os
from pathlib import Path
import signal
import sys

xlib = ctypes.CDLL(ctypes.util.find_library('X11'))
xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
xlib.XOpenDisplay.restype = ctypes.c_void_p
xlib.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
xlib.XDefaultRootWindow.restype = ctypes.c_ulong
xlib.XCreateSimpleWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                                     ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong]
xlib.XCreateSimpleWindow.restype = ctypes.c_ulong
xlib.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
xlib.XInternAtom.restype = ctypes.c_ulong
xlib.XSetSelectionOwner.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
xlib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
connection = xlib.XOpenDisplay(os.environ['DISPLAY'].encode())
if not connection:
    raise RuntimeError('Cannot connect to private X server')
owner = xlib.XCreateSimpleWindow(connection, xlib.XDefaultRootWindow(connection), 0, 0, 1, 1, 0, 0, 0)
xlib.XSetSelectionOwner(connection, xlib.XInternAtom(connection, b'_NET_SYSTEM_TRAY_S0', 0), owner, 0)
xlib.XSync(connection, 0)
Path(sys.argv[1]).touch()
signal.pause()
PY
tray_pid=$!
for _ in {1..50}; do
	if [[ -e "$work_dir/tray-ready" ]] || ! kill -0 "$tray_pid" 2>/dev/null; then
		break
	fi
	sleep 0.1
done
if [[ ! -e "$work_dir/tray-ready" ]]; then
	echo "the stand-in for the tray did not become ready" >&2
	exit 1
fi

export SHARER_CONFIG_DIR="$XDG_CONFIG_HOME/sharer"
"$binary" --init litterbox >/dev/null
database="$SHARER_CONFIG_DIR/sharer.sqlite3"
capture_directory="$HOME/Pictures/ShareR"
sample_directory="$capture_directory/$(date +%Y-%m)"
mkdir -p "$sample_directory"

# Earlier captures for the history. Like the document below, they show nothing real.
convert -size 960x600 xc:'#F7F3EA' \
	-fill '#D9572B' -draw 'rectangle 60,60 220,540' -fill '#E8A33D' -draw 'rectangle 230,60 390,540' \
	-fill '#6FAE8F' -draw 'rectangle 400,60 560,540' -fill '#2B7A8C' -draw 'rectangle 570,60 730,540' \
	-fill '#23323B' -draw 'rectangle 740,60 900,540' "$sample_directory/color-study.png"
convert -size 800x600 xc:'#E6EEF0' -fill none -stroke '#FFFFFF' -strokewidth 26 \
	-draw 'line 0,170 800,120' -draw 'line 190,0 260,600' -draw 'line 560,0 520,600' -draw 'line 0,460 800,430' \
	-stroke '#D9572B' -strokewidth 10 -draw 'polyline 90,452 243,446 212,158 545,136 531,436 720,433' \
	-fill '#FFFFFF' -draw 'circle 90,452 90,468' -draw 'circle 720,433 720,449' "$sample_directory/route-map.png"
# A quote in a path would end the SQL text too early.
capture_directory_sql="${capture_directory//\'/\'\'}"
sample_directory_sql="${sample_directory//\'/\'\'}"

sqlite3 "$database" <<SQL
UPDATE settings
SET value = CAST(json_set(
    CAST(value AS TEXT),
    '$.capture_directory', '$capture_directory_sql',
    '$.capture_naming.mode', 'custom',
    '$.capture_naming.custom_name', 'design-review',
    '$.auto_upload_captures', json('false'),
    '$.save_captures', json('true'),
    '$.completion_sound', json('false'),
    '$.copy_link_after_upload', json('false'),
    '$.minimize_to_tray', json('false'),
    '$.start_at_login', json('false'),
    '$.settings_mode', 'simple',
    '$.onboarding_complete', json('true')
) AS BLOB)
WHERE key = 'application';
DELETE FROM upload_history;
-- An ended link, one without a known end, one that still works, and a local file.
INSERT INTO upload_history (created_at, uploaded_at, original_name, size_bytes, link, delete_url, expires_at, local_path)
VALUES
    (strftime('%s', 'now') - 180000, strftime('%s', 'now') - 180000, 'capture-hdr.jpg', 7340032, 'https://files.example/capture-hdr.jpg', '', '1 hour (requested)', ''),
    (strftime('%s', 'now') - 93600, strftime('%s', 'now') - 93600, 'release-notes.pdf', 2411725, 'https://files.example/release-notes.pdf', 'https://files.example/private-delete/fixture-only', 'managed by Custom', ''),
    (strftime('%s', 'now') - 7200, strftime('%s', 'now') - 7200, 'color-study.png', $(stat -c %s "$sample_directory/color-study.png"), 'https://files.example/color-study.png', '', '72 hours (requested)', '$sample_directory_sql/color-study.png'),
    (strftime('%s', 'now') - 3600, 0, 'route-map.png', $(stat -c %s "$sample_directory/route-map.png"), '', '', '', '$sample_directory_sql/route-map.png');
SQL
last_sample="$(sqlite3 "$database" 'SELECT max(id) FROM upload_history;')"
if [[ "$(sqlite3 "$database" "SELECT json_extract(value, '$.auto_upload_captures') || ':' || json_extract(value, '$.save_captures') FROM settings WHERE key = 'application';")" != '0:1' ]]; then
	echo "screenshot profile did not retain local-only capture settings" >&2
	exit 1
fi

# A synthetic document, shown on this private X server, is captured by ShareR
# itself. The resulting preview is not injected into a component or screenshot.
convert -size 600x400 xc:'#F2F5F7' \
	-font "$project_root/assets/fonts/Archivo-SemiBold.ttf" \
	-fill '#17372F' -draw 'roundrectangle 24,24 576,105 12,12' \
	-fill '#82E0BF' -pointsize 28 -annotate +48+75 'Release checklist' \
	-fill '#203C38' -pointsize 20 -annotate +82+162 'Capture the important details' \
	-annotate +82+224 'Review before sharing' -annotate +82+286 'Keep a local copy' \
	-fill '#4FA98A' -draw 'roundrectangle 46,144 62,160 3,3' \
	-draw 'roundrectangle 46,206 62,222 3,3' -draw 'roundrectangle 46,268 62,284 3,3' \
	-font "$project_root/assets/fonts/Archivo-Regular.ttf" \
	-fill '#637B8D' -pointsize 16 -annotate +46+350 'Synthetic screenshot fixture · no personal data' \
	"$work_dir/document.png"
convert -size "${screen_width}x${screen_height}" gradient:'#2F4A5E'-'#8C5A4A' "$work_dir/wallpaper.png"
# This form of display ends with an error code although it has drawn the wallpaper.
display -window root "$work_dir/wallpaper.png" >/dev/null 2>&1 || true
display -title 'ShareR synthetic fixture' -geometry +1200+180 "$work_dir/document.png" >"$work_dir/fixture.log" 2>&1 &
fixture_pid=$!
fixture_window=""
for _ in {1..100}; do
	fixture_windows="$(xdotool search --onlyvisible --name '^ShareR synthetic fixture$' 2>/dev/null || true)"
	if [[ -n "$fixture_windows" ]]; then
		fixture_window="${fixture_windows%%$'\n'*}"
		break
	fi
	if ! kill -0 "$fixture_pid" 2>/dev/null; then
		echo "synthetic fixture exited before opening a window" >&2
		sed -n '1,160p' "$work_dir/fixture.log" >&2
		exit 1
	fi
	sleep 0.1
done
if [[ -z "$fixture_window" ]]; then
	echo "synthetic fixture window did not appear" >&2
	exit 1
fi
xdotool windowmove "$fixture_window" 1200 180 windowsize "$fixture_window" 600 400
sleep 0.25
fixture_x=""
fixture_y=""
fixture_width=""
fixture_height=""
while IFS='=' read -r property value; do
	case "$property" in
	WIDTH) fixture_width="$value" ;;
	HEIGHT) fixture_height="$value" ;;
	esac
done < <(xdotool getwindowgeometry --shell "$fixture_window")
# The position that getwindowgeometry prints counts the window frame twice. The pointer
# shows where the document really starts.
xdotool mousemove --window "$fixture_window" 0 0
while IFS='=' read -r property value; do
	case "$property" in
	X) fixture_x="$value" ;;
	Y) fixture_y="$value" ;;
	esac
done < <(xdotool getmouselocation --shell)
if [[ ! "$fixture_x" =~ ^[0-9]+$ || ! "$fixture_y" =~ ^[0-9]+$ || "$fixture_width:$fixture_height" != 600:400 ]]; then
	echo "cannot determine the synthetic fixture's client coordinates" >&2
	exit 1
fi

# What a window shows. An image file would also contain the time.
picture_of() {
	timeout --kill-after=1s 10s import -window "$1" -depth 8 rgb:- | sha256sum
}

# Animations have ended and pictures from the background have arrived once a window
# looks the same several times in a row. Leaves that picture in still_picture.
still_picture=""
wait_until_still() {
	local current
	local unchanged=0
	still_picture=""
	for _ in {1..100}; do
		if current="$(picture_of "$1")"; then
			if [[ "$current" == "$still_picture" ]]; then
				unchanged=$((unchanged + 1))
				if ((unchanged >= 3)); then
					return 0
				fi
			else
				unchanged=0
				still_picture="$current"
			fi
		fi
		sleep 0.1
	done
	echo "a window does not come to rest: $(xdotool getwindowname "$1" 2>/dev/null || true)" >&2
	return 1
}

window_id=""
find_app_window() {
	local log_file="$1"
	local window_ids
	window_id=""
	for _ in {1..300}; do
		window_ids="$(xdotool search --onlyvisible --name '^ShareR$' 2>/dev/null || true)"
		if [[ -n "$window_ids" ]]; then
			window_id="${window_ids%%$'\n'*}"
			break
		fi
		if ! kill -0 "$app_pid" 2>/dev/null; then
			echo "ShareR exited before opening a window" >&2
			sed -n '1,160p' "$log_file" >&2
			exit 1
		fi
		sleep 0.1
	done
	if [[ -z "$window_id" ]]; then
		echo "ShareR window did not appear" >&2
		exit 1
	fi
	xdotool windowsize "$window_id" "$window_width" "$window_height" windowmove "$window_id" 0 0
	timeout 5s xdotool windowactivate --sync "$window_id"
}

launch_app() {
	"$binary" >"$1" 2>&1 &
	app_pid=$!
	find_app_window "$1"
}

capture_view() {
	local filename="$1"
	# A pointer that leaves over the corner of the window ends the focus ring of the
	# keyboard and hovers over nothing.
	xdotool mousemove --window "$window_id" "$((window_width - 1))" "$((window_height - 1))"
	sleep 0.1
	xdotool mousemove "$((screen_width - 1))" "$((screen_height - 1))"
	wait_until_still "$window_id"
	import -window "$window_id" "$gallery_dir/$filename"
	finish_picture "$filename" "$window_width $window_height"
}

finish_picture() {
	mogrify -strip "$gallery_dir/$1"
	if [[ "$(identify -format '%w %h' "$gallery_dir/$1")" != "$2" ]]; then
		echo "unexpected screenshot size: $1" >&2
		exit 1
	fi
	latest_view="$1"
}

# Pages are reached with the keyboard only: a changed layout must not break this script.
# The view has to look different afterwards, or the gallery would show one page twice.
press_for_view() {
	local filename="$1"
	local before="$still_picture"
	local current
	shift
	timeout 5s xdotool windowactivate --sync "$window_id"
	xdotool key --clearmodifiers "$@"
	for _ in {1..50}; do
		if current="$(picture_of "$window_id")" && [[ "$current" != "$before" ]]; then
			break
		fi
		sleep 0.1
	done
	capture_view "$filename"
	if [[ "$still_picture" == "$before" ]]; then
		echo "$filename shows nothing new after pressing: $*" >&2
		exit 1
	fi
}

launch_app "$work_dir/sharer.log"
capture_view capture.png

# The global shortcut hides the window and covers the screen with the selector: the
# visible window of ShareR that is as large as the screen.
xdotool key --clearmodifiers ctrl+Print
full_screen="0,0 ${screen_width}x${screen_height}"
selector_stable=0
for _ in {1..100}; do
	selector_bounds=""
	for selector_window in $(timeout --kill-after=1s 3s xdotool search --onlyvisible --class '^sharer$' 2>/dev/null || true); do
		selector_bounds="$(timeout --kill-after=1s 3s xdotool getwindowgeometry --shell "$selector_window" 2>/dev/null |
			awk -F= '{ value[$1] = $2 } END { print value["X"] "," value["Y"] " " value["WIDTH"] "x" value["HEIGHT"] }' || true)"
		if [[ "$selector_bounds" == "$full_screen" ]]; then
			break
		fi
	done
	if [[ "$selector_bounds" == "$full_screen" ]]; then
		selector_stable=$((selector_stable + 1))
		if ((selector_stable >= 3)); then
			break
		fi
	else
		selector_stable=0
	fi
	sleep 0.1
done
if ((selector_stable < 3)); then
	echo "region selector did not reach stable full-screen bounds" >&2
	exit 1
fi
# Capture the document content, leaving the displayed fixture's bottom edge out.
# The final text baseline is y=350; the inset keeps a clear lower margin.
# ShareR hides its window during region selection, revealing the fixture below.
xdotool mousemove "$((fixture_x + 1))" "$((fixture_y + 1))"
wait_until_still root
xdotool mousedown 1 mousemove "$((fixture_x + 300))" "$((fixture_y + 200))" \
	mousemove "$((fixture_x + 599))" "$((fixture_y + 375))"
wait_until_still root
import -window root "$gallery_dir/region.png"
finish_picture region.png "$screen_width $screen_height"
xdotool mouseup 1
local_capture=""
for _ in {1..150}; do
	local_capture="$(sqlite3 -cmd '.timeout 1000' "$database" "SELECT local_path FROM upload_history WHERE link = '' AND local_path != '' AND id > $last_sample ORDER BY id DESC LIMIT 1;")"
	if [[ -n "$local_capture" && -s "$local_capture" ]]; then
		break
	fi
	sleep 0.1
done
if [[ -z "$local_capture" || ! -s "$local_capture" ]]; then
	echo "ShareR did not save the local fixture capture" >&2
	exit 1
fi
find_app_window "$work_dir/sharer.log"
capture_view capture-result.png

press_for_view history.png ctrl+2

# The settings show where captures go. The folder of this run would be a strange example, and
# nothing is saved any more.
stop_app
sqlite3 "$database" "UPDATE settings SET value = CAST(json_set(CAST(value AS TEXT),
    '$.capture_directory', '/home/you/Pictures/ShareR') AS BLOB) WHERE key = 'application';"
launch_app "$work_dir/sharer.log"

press_for_view settings-general.png ctrl+comma
# Tab enters the list of sections, and the arrow keys walk through it.
press_for_view settings-capture.png Tab Down
press_for_view settings-upload.png Down
press_for_view settings-privacy.png Down

# First run has a separate empty profile; do not complete setup or capture here.
stop_app
export HOME="$work_dir/fresh-home"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
export SHARER_CONFIG_DIR="$XDG_CONFIG_HOME/sharer"
# A desktop session names the pictures folder, which is where captures go by default.
mkdir -p "$HOME/Pictures" "$XDG_CONFIG_HOME"
# shellcheck disable=SC2016 # The file contains the name of the variable.
echo 'XDG_PICTURES_DIR="$HOME/Pictures"' >"$XDG_CONFIG_HOME/user-dirs.dirs"
launch_app "$work_dir/sharer-fresh.log"
capture_view onboarding.png
stop_app

final_hash="$(sha256sum <"$binary")"
if [[ "${final_hash%% *}" != "$source_hash" ]]; then
	echo "frozen binary changed during screenshot generation" >&2
	exit 1
fi
mkdir -p "$output_dir"
for screenshot in capture.png region.png capture-result.png history.png settings-general.png \
	settings-capture.png settings-upload.png settings-privacy.png onboarding.png; do
	if [[ ! -s "$gallery_dir/$screenshot" ]]; then
		echo "failed to create $screenshot" >&2
		exit 1
	fi
	cp -- "$gallery_dir/$screenshot" "$output_dir/$screenshot"
done
echo "Generated full-application screenshots in $output_dir"
echo "Binary SHA-256: $source_hash"
echo "Linux/Xvfb, 1000x680 logical pixels, 200% scale; independent visual review still required."
