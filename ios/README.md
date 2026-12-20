# OpenRB-338 for iPad

An unofficial iPad build of [OpenRB-338](https://github.com/pingw33n/OpenRB-338) by pingw33n:
a SwiftUI app around the unchanged Rust engine and panel. It is built and installed from Xcode;
there is no App Store release. Step-by-step install instructions are in the main `README.md`, "Install on an iPad".

## Minimum iPadOS

The app runs on iPadOS 17.0 and later (`IPHONEOS_DEPLOYMENT_TARGET`,
the lowest the code allows). SwiftUI's `@Observable` and `@Bindable` need 17. Two
newer APIs are behind availability checks: from iPadOS 27 the app watches the session's
`didBecomeInactiveNotification` (with its deactivation context), before 27 the classic
`interruptionNotification`; both lead to the same handling. The Rust library is built for
rustc's default minimum, which is lower. Checked on the iOS 17.0 simulator (iPad Pro 11-inch,
4th generation): the panel at 60 fps, Play, an interruption and Play again.

## Building the Rust side

```sh
scripts/build-ios.sh          # release (default)
scripts/build-ios.sh debug
```

The Xcode project runs this script in its `BuildRust` target before the app target, then
compiles Swift against the header in `crates/orb-ios/include` and links `liborb_ios.a` from
Cargo's folder for the SDK (`target/aarch64-apple-ios{,-sim}/release`). It does not go
through the XCFramework: Xcode copied that before the Rust build had refreshed it.

It builds `crates/orb-ios` for `aarch64-apple-ios` (device) and `aarch64-apple-ios-sim`
(simulator, Apple silicon Macs) and writes `target/ios/OrbIOS.xcframework`, with the header
`orb_ios.h` and a module map, so Swift can `import OrbIOS`. Both targets come with the pinned
toolchain (`rust-toolchain.toml`); rustup installs them on first use.

## The C interface (`crates/orb-ios/include/orb_ios.h`)

Two handles, one per thread, because the player is split that way (`orb-player`'s `Player` and
`Audio`):

| Handle | Thread | Functions |
|---|---|---|
| `OrbApp` | main | `orb_app_new`, `orb_app_free`, `orb_app_open_song`, `orb_app_open_mod`, `orb_app_is_modified`, `orb_app_has_file`, `orb_app_song_name`, `orb_app_song_path`, `orb_app_save`, `orb_app_save_to`, `orb_app_new_song`, `orb_app_write_copy`, `orb_app_restore`, `orb_app_set_mods_dir`, `orb_app_report`, `orb_app_play`, `orb_app_stop`, `orb_app_tick`, `orb_app_output_errors`, `orb_app_overruns`, `orb_app_frames`, `orb_app_take_audio` |
| `OrbAudio` | audio render block | `orb_audio_render`, `orb_audio_free` |

- `orb_app_new` starts on a new song with the built-in drum kit and the desktop app's four
  starter patterns (`orb_ui::template`), so Play is heard without a file.
- `orb_app_take_audio(app, rate)` moves the audio half out once, for a device at `rate` Hz.
  At 44100 the engine's samples go out unchanged; at any other rate they pass through
  `orb-player`'s resampler (the same one the desktop and web outputs use).
- `orb_audio_render(audio, left, right, frames)` is the render block's whole body: it fills
  two deinterleaved float buffers, takes no lock and does not allocate.
- `orb_app_tick` should run regularly on the main thread: it frees what the audio thread
  handed back (replaced songs) and returns whether the song plays.
- Nothing reads an `OrbAudio` from the main thread. What the audio thread reports comes back
  through `OrbApp`: `orb_app_output_errors` (resampler failures, the player's snapshot) and
  `orb_app_overruns` (render calls that took longer than the audio they produced, an atomic
  counter).

The panel's renderer (`OrbView`, `src/view.rs`) draws on a `CAMetalLayer` the app owns:
`orb_view_new(layer, width, height, scale)`, `orb_view_resize`, `orb_view_frame(view, now)`
once per display-link tick, `orb_view_reload_images` when drawing resumes (the display link is
paused while the app is not active: iPadOS drops GPU work sent then), `orb_view_free`. It runs one egui pass of upstream's panel (`orb_ui::app::App`, no menu bar, made as the
desktop binary makes it, on the same `Link` and player as the audio) and paints it with
egui-wgpu on Metal; no eframe, no winit. The device asks for wgpu's downlevel limits at the
adapter's texture size: the full defaults need 16 inter-stage shader variables, and the iOS
simulator's GPU has 15.

Tests (`cargo test -p orb-ios`):

- the interface's render equals `Audio::render_f32` called directly;
- the C functions round-trip, including a 48 kHz device;
- 171 corpus songs played through the interface equal the offline export (what `orb render`
  writes) sample for sample, and their reference WAV hashes.

## Audio: session, interruptions, background

`AudioHost.swift` owns the session (playback category) and an `AVAudioEngine` whose source
node calls `orb_audio_render`.

- The output runs in the foreground at all times, so the panel's own Play is heard at once.
  In the background it runs only while a song plays: it is released as soon as a stopped app
  leaves, and a second after a song stops there.
- When the system makes the session inactive (a call, Siri), the song is stopped and the engine
  with it. The main thread's tick (every 100 ms) starts the output again once the system allows
  it, at most once a second, so the Stop is rendered and the panel shows the song stopped.
  Play then works without a restart. A configuration change (new route or rate) restarts the
  output the same way. When the output device goes away (headphones unplugged), the song stops.
- The debug status line shows playing or stopped, whether the output runs, the overrun count
  (`orb_app_overruns`) and the resampler errors. A Debug build also logs it every 2 seconds,
  with the time rendered (`orb_app_frames`), under subsystem `local.openrb338.ipad`.

Simulator checks run from the command line. A Debug build takes `-autoplay` (Play through the
panel's path, the Link), `-awake` (the screen does not lock while the app is in front, for long
runs on the iPad read from screenshots) and steps `-at <seconds> <action>`, where the action is `play`, `stop`,
`interrupt` (the path of a system deactivation), `route` (the output device gone and the engine
stopped for the new route) or `open:<file>` (a song in the app's Documents folder). Watch the log
with

```sh
xcrun simctl spawn <device> log stream --level info --predicate 'subsystem == "local.openrb338.ipad"'
```

To send the app to the background, launch another app, for example
`xcrun simctl launch <device> com.apple.Preferences`.

Checked in the simulator:
- `interrupt` while playing: the output stopped, came back a second later with the song shown
  stopped, and `play` was heard again (the rendered time advanced).
- `route` while playing: the song stopped, and `play` was heard again.
- In the background while playing, the song kept rendering, and the output was released a
  second after `stop`. A stopped app released the output as soon as it went to the background.

- Overruns: "Mutilated Species II" (the largest shipped song) copied into Documents
  and played with the panel drawing: one overrun in a first run of 330 s, which shared the
  Mac with builds and a second simulator; 0 in a second run of 318 s with the Mac otherwise
  idle. The simulator shares the Mac's CPU, so a device run is the one that counts.

A real call, Siri and unplugging headphones were checked on an iPad.

## The panel on screen

The whole panel is fitted to the window by upstream's own fit (`View::fit_size`), so it fills
the window's height with the desk art at the sides; there is no scrolling. The status bar and
the home indicator are hidden. While the window is taller than wide, a "turn to landscape"
message covers the panel and its drawing pauses; the song is not affected.

Screenshots: `docs/panel-land-11.jpg`, `docs/panel-land-13.jpg` (iPad Pro 11-inch
and 13-inch (M5) simulators, landscape) and `docs/panel-portrait-{11,13}.jpg` (portrait).

The simulator cannot be rotated from the command line, and iPadOS refuses an app's own
`requestGeometryUpdate` in its windowing mode. Rotate with Device Hub's Rotate Left button
(Xcode 27 has no Simulator app), then take the screenshot with
`xcrun simctl io <device> screenshot <file>`.

## Touch

`MetalPanelView` has multi-touch on and forwards every `UITouch` to `orb_app_touch(app, id,
phase, x, y)`: the phase (`ORB_TOUCH_BEGAN`, `MOVED`, `ENDED`, `CANCELLED`), the position in
points from the view's top left (`touch.location(in:)`), and an id it gives the touch at its
began and drops at its end. `orb-ios` queues them (`src/touch.rs`) and the next
`orb_view_frame` passes them to egui as `Event::Touch`, except a touch that starts over an egui
window above the panel (the error box): that one finger becomes the pointer, so it can press
the window's buttons.

In `orb-ui` the touch path (`controller/touch.rs`, turned on by `enable_touch`, which
`OrbApp::run_pass` calls) gives each finger its own grab: at touch-down it takes what a mouse
press at that point would take (`touch_target_at`, egui's hit rule), and then feeds that
control the mouse's gesture math with its own position: knobs and faders drag, buttons press at
touch-down and show pressed while held, repeat buttons repeat, step strips paint across a drag,
instrument areas select. A cancelled touch puts back what it changed on a knob, fader or step
strip. A button cannot be put back, so a touch that starts within 20 points of the
screen's edge (`EDGE`), where iPadOS's swipes start, holds a button's press (or a repeat
button's first step) until the finger lifts; when iPadOS cancels the touch, the button has not
acted. Away from the edges buttons act at touch-down, as with the mouse. The buttons this
concerns: the bottom row's shuffle, steps up and down, and the 909's flam; the transport's
mode switch and loop at the top.

**Fine adjustment** (the sideways gesture): while a knob's or fader's finger is
more than 48 panel units (`FINE_DISTANCE`, about 96 points on the 13-inch iPad) left or right of
the control's center, its drag is fine: 5 times the travel for the same change
(`FINE_TRAVEL`), the desktop's Shift on a knob. Faders get it too, though the desktop has no fine mode for them. Move the finger off to the side,
then up or down; back over the control the drag is coarse again. Each switch goes on from where
the control and the finger are (`fine_touch`), so the value does not jump.

Measured on an iPad Air 13-inch (M4), "Mutilated Species
II" with its mod playing and the panel drawing, Debug build: the panel at 60 fps, the app at
38% of one core (median over 30 s, 42% at most), 267 MiB of memory, 0 overruns.

The Debug status also shows the panel's frame rate (`panel N fps`, frames drawn over the last
second). The app's CPU use can be recorded from the command line with the iPad on
the cable; attaching to the app is refused, so record all processes and pick out OpenRB338's
rows (`activity-monitor-process-live`, `% CPU`, of one core):

```sh
xcrun xctrace record --template 'Activity Monitor' --device <UDID> --all-processes \
    --time-limit 30s --output cpu.trace
xcrun xctrace export --input cpu.trace \
    --xpath '/trace-toc/run[@number="1"]/data/table[@schema="activity-monitor-process-live"]'
```

A Debug build's `-at <seconds> tap:<x>,<y>` sends a touch down and up at view points through
`orb_app_touch`. On the 13-inch simulator in landscape the panel's Play is at 315.6,67.8 and
Stop at 380.4,67.8: tapping them played and stopped the song (2026-12-11).

## Songs and mods: the library

The app keeps its songs in `Songs/` and its mods in `Mods/`, in its
Documents folder. The Files app shows it as "On My iPad › OpenRB-338", and Finder shows it
under the iPad's Files tab with the cable plugged in. Copy files in or delete them there; the
app reads the two folders again each time the library opens. Subfolders one level down show as
sections.

Two ways to pick a file:

- **The library**: the "Library" button at the top of the left margin opens a sheet with the
  Songs and the Mods; a tap opens one. The song keeps playing while the sheet is up.
  The search field at its top filters the tab shown: every word typed must appear in the file
  name or its section (folder), in any case and with or without accents. Mods are matched by
  file name, not by the name inside the mod.
- **Import…** in that sheet opens the system file picker (iCloud Drive, On My iPad, other
  providers). The chosen file is copied into the library and opened.

A song or mod sent to the app (AirDrop, "Open in", tapping one in the Files app) is copied in
and opened too. A file of the same name and the same content is reused; another file of the
same name is stored as "Name 2". Extensions are matched in any case (`.RBS`, `.RBM`).

A song opens with the mod it names when that mod is in `Mods/` (top level only: the lookup is
the desktop's, by the mod's INFO name). A missing mod plays the built-in kit and the panel's
message names it. A mod tapped in the library replaces the kit; its splash picture shows in the
808's window, and the rest of the panel keeps the modern look.

Mods must be recrypted for orb, which the desktop app requires too. A mod that is not shows a
message and the kit stays. Recrypt on the Mac with the CLI and add the result to the library:

```sh
cargo run --release -p orb-cli -- mod recrypt --rb20ful RB20FUL.DAT "IN.rbm" -o OUT.rbm
```

`RB20FUL.DAT` comes from the ReBirth 2.01 CD. A mod that is already recrypted is copied
unchanged without it. Most mods in circulation (for example the
[rb-mods](https://github.com/pingw33n/rb-mods) collection) are already recrypted.

The file handling (folders, listing, import) is a small Swift package, `ios/Library`
(`OrbLibrary`), plain Foundation, which the Swift-only repo can take as is. Its tests run on the
Mac:

```sh
cd ios/Library && swift test
```

The app allows one window (`UIApplicationSupportsMultipleScenes` is false, and Xcode's generated
scene manifest is off so that the key in `Info.plist` is used): with several windows a file sent
to the app opened a second panel drawing the same player.

A file that cannot be added shows its reason in the panel's message box. Each open is logged
with its time (category `library`): with 320 mods in `Mods/`, a song opened
in 180 to 350 ms in the simulator, because the lookup reads every mod to find the one named.

Debug script actions for the simulator (with `-at <seconds>`): `library` shows the sheet,
`close` hides it, `import:<path>` imports a file as the picker does, `search:<text>` types in the search field,
`pick:<file name>` opens
a song or mod from it. `xcrun simctl openurl <device>
file:///path/to/song.rbs` sends a file to the app. Screenshots: `docs/library-filled.jpg`,
`docs/library-empty.jpg`, `docs/song-with-mod.jpg` (a song with its mod, Pitch Black Edition),
`docs/mod-tool.jpg` (a mod chosen in the library), `docs/import-picked.jpg` (a song picked with Import… from a folder beside `Songs/`, copied in and opened).

## Saving songs

The **Song** button, under Library in the left margin, opens a menu
with the song's name as its header ("(not saved)" after it while it has unsaved changes) and
New, Save, Save As…. An orange dot on the button marks unsaved changes. With a hardware
keyboard, ⌘N, ⌘S and ⌘⇧S do the same (the app's commands).

- **Save** writes the song to its file in the library, as the desktop's Save does. A song with
  no file (New, or restored without one) asks for a name, as Save As does.
- **Save As…** asks for a name, prefilled with the song's, and writes `Songs/<name>.rbs`, at
  the top of `Songs/` (move it into a folder with the Files app). Spaces around the name are
  trimmed, `/` and `:` become `-`, and `.rbs` is added unless it is typed. An empty name asks
  again. A name already in `Songs/` (in any case) asks whether to replace that file, which
  keeps its own name. The song then belongs to the new file; the file it came from is
  unchanged.
- **New** starts the song the app starts with: the template's four patterns on the built-in
  kit, Untitled.
- Before New, and before a song from the library, from Import… or sent from another app
  replaces a song with unsaved changes, the app asks: **Save**, **Don't Save** or **Cancel**.
  A song sent from another app is added to the library first, then asked about. A mod is not
  asked about: it changes the kit, not the song.
- A song is saved in the ReBirth 2.x format (RBS 4.2), as the desktop saves. A ReBirth 1.x
  song saved keeps its name and becomes a 2.x file.
- A failed write says why in the panel's message box, naming the file; the song keeps its
  changes.

**The recovery copy.** When the app goes to the background with unsaved changes, it writes the
song to `Documents/.Recovery/song.rbs`, with the file it belongs to in `song.json` (hidden, so
neither the Files app nor the library shows it). The song's own file changes only on Save. If
iPadOS ends the app, the next launch reopens the changed song from the copy, with its own file
and still marked changed, and the panel says "Restored unsaved changes to <name>." The copy is
dropped once the changes are saved or dropped, or when the app goes to the background with no
unsaved changes. It is written when the app leaves the screen, so a crash in the foreground has
no copy. The write took 1 to 2 ms in the simulator ("recovery copy … written in … ms", category
`song`).

Debug script actions for the simulator (with `-at <seconds>`, next to the library's):
`drag:<x>,<y>,<dy>` drags a finger from x,y by dy points through `orb_app_touch` (on a knob, a
change to the song); `new`, `save`, `saveas`; `name:<text>` types a name in Save As…'s prompt
and presses Save; `answer:save`, `answer:dontsave`, `answer:cancel` answer the question;
`replace` and `cancel` answer the Replace question. On the 13-inch simulator in landscape the
first 303's cutoff knob is at 481.5,155.8. For example, a song changed, sent to the background
and ended, then launched again:

```sh
xcrun simctl launch <device> com.example.OpenRB338 -at 1 pick:Alpha.rbs -at 2 drag:481.5,155.8,-40
xcrun simctl launch <device> com.apple.Preferences
xcrun simctl terminate <device> com.example.OpenRB338
xcrun simctl launch <device> com.example.OpenRB338
```

`idb ui tap --udid <device> 28 96` taps the Song button (13-inch, landscape).

Checked in the simulator with real taps and keys through
`idb`: Save As… to a new name, to a name in use (Cancel, then Replace), to an empty name; Save on
the question for a song with a file and for a new song (the name prompt, then the other song
opened); Don't Save; Cancel; a song sent with `simctl openurl` added to `Songs/` and asked about
before it opened; ⌘S, ⌘⇧S and ⌘N; the recovery copy restored after `simctl terminate`, then saved.
The Release build compiles for the device.

Screenshots: `docs/song-menu-saved.jpg`, `docs/song-menu-unsaved.jpg` (the menu, without and
with unsaved changes), `docs/song-question.jpg` (the question over the library sheet).

## Signing

The project leaves the team empty and uses the bundle id `com.example.OpenRB338`. Pick your own
team and a unique bundle id under Signing & Capabilities before building for a device. With a
free Apple ID (a Personal Team) an install expires after 7 days and must be reinstalled from
Xcode; a free team also allows only a few apps and devices at a time.

## Installing on the iPad from the command line

The app to install is the Release build (optimized;
no Debug status or script actions), named "OpenRB-338", bundle id
`com.example.OpenRB338` (set your own; the log subsystem stays
`local.openrb338.ipad`). Installing over it keeps its library. The shared scheme's Run builds Release too, so Run in Xcode gives the
same app. With the iPad on the cable, from `ios/`:

```sh
xcodebuild -scheme OpenRB338 -configuration Release -destination 'id=<UDID>' \
    -derivedDataPath <dd> -allowProvisioningUpdates build
xcrun devicectl device install app --device <UDID> <dd>/Build/Products/Release-iphoneos/OpenRB338.app
xcrun devicectl device process launch --device <UDID> com.example.OpenRB338
```

For the simulator, the scheme's Release build works too: the app target leaves out the Intel
slice for simulators (`EXCLUDED_ARCHS[sdk=iphonesimulator*] = x86_64`), which the Rust library
does not build:

```sh
xcodebuild -scheme OpenRB338 -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M5)' build
```

For the Debug build (status text, script actions with `-at`), build with
`-configuration Debug` and install from `Debug-iphoneos`: the same bundle id, so it replaces the
Release app and keeps the library. Arguments to the app go after `--` in `devicectl device
process launch`.

`xcrun devicectl list devices` gives the UDID. `-allowProvisioningUpdates` registers the iPad
and makes the development profile, as Run in Xcode does. The first launch after a new
certificate is refused until it is trusted on the iPad (Settings › General › VPN & Device
Management). `xcrun devicectl device capture screenshot --device <UDID> --destination <png>`
takes a screenshot of the iPad.
