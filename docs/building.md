# Building and packaging

How orb (the CLI, crate `orb-cli`) and OpenRB-338 (the UI, crate `orb-ui`) are built for release on the six
targets, locally and in GitHub Actions (task-108). The installers and bundles (.dmg, Windows
installer, AppImage) and the draft release build on this (tasks 110 to 113; the .dmg is
described under "The macOS app and .dmg").

Neither program needs a Propellerhead file at build or run time: the standard mod is
`assets/Standard.rbm`, embedded in the binaries. No step here fetches any other ReBirth file.
The project is licensed GPL-3.0-only (`LICENSE` is the verbatim GPLv3 text; `license` in
`Cargo.toml` is `GPL-3.0-only`), and every package ships `LICENSE`. Nothing is signed (see
"What the system shows for an unsigned download").

## Targets

Every OS has an amd64 and an arm64 variant:

| Target | Package | Notes |
|---|---|---|
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | `.tar.gz`, `.AppImage` | built on Ubuntu 22.04: glibc 2.35 or newer; the AppImage is described under "The AppImage"; it bundles three X11 keyboard libraries and nothing else |
| `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | `.zip` | MSVC, not gnu: it is what Rust, eframe's wgpu and the runners use; `cargo-xwin` cross-builds it from a Mac or Linux |
| `x86_64-apple-darwin`, `aarch64-apple-darwin` | `.tar.gz` | two packages, no universal binary (nor in the `.dmg`: one image per architecture, below) |

A package is `OpenRB-338-<YYYY.MMDD.HHMM>-<target>.tar.gz|zip` holding a folder of the same
name with `orb` (`orb.exe`), `orb-play` (`orb-play.exe`), `OpenRB-338` (`OpenRB-338.exe`), `LICENSE` and `README.txt`. The
binaries are built with `--locked` and the `dist` profile (below).
The Linux `.tar.gz` also holds `OpenRB-338.svg` (`assets/ui/app_icon.svg`) and `OpenRB-338.desktop`
(task-178: the AppImage's entry, from `scripts/OpenRB-338.desktop.in`, with `@DIR@` in `Exec` and
`Icon`); its `README.txt` has the one-line `sed` that installs the menu entry.

### The dist profile (task-132)

Decided by the user (2026-10-28): link-time optimization is for packaging only. `Cargo.toml` has

```toml
[profile.dist]
inherits = "release"   # opt-level 3 (opt-level "s" was rejected: the engine's speed), unwinding panics
lto = "fat"
codegen-units = 1
strip = true
```

`scripts/build.sh` (so `package.sh`, `build-all.sh`, `package-dmg.sh`, the Docker path and every
package job of `release.yml`) builds with `--profile dist` and takes the binaries from
`target/<target>/dist/`. `cargo build --release` and `scripts/macos-dev-app.sh` are unchanged
(`macos-app.sh` renders the icon with a release `ui-art`, which is not shipped). A dist build
takes minutes more than a release build (about 1.5 to 3 minutes per target here). Nothing reads
`PROFILE` (`crates/orb-ui/build.rs` uses `OUT_DIR` and the version variables only), so the profile
changes no behavior.

Fidelity: a dist-built `orb` (`target/aarch64-apple-darwin/dist/orb compare --manifest
tests/refs/manifest.json --mod-dir DIR`, the mods from `orb mod recrypt --iso "$ORB_CD_ISO" -o
DIR`) compares 175 of 175 corpus songs equal, as the release build does.

Sizes on this Mac (2026-10-28, bytes; release profile with `strip = symbols`, then dist):

| Target | Binary `orb` | Binary `OpenRB-338` | Package |
|---|---|---|---|
| aarch64-apple-darwin | 5,924,320 to 5,418,736 | 21,058,864 to 14,981,536 | .tar.gz 15,417,562 to 11,888,843 |
| x86_64-apple-darwin | 6,170,656 to 5,749,832 | 22,011,896 to 16,373,416 | .tar.gz 15,940,752 to 12,531,940 |
| aarch64-pc-windows-msvc | 5,666,816 to 5,509,120 | 21,507,072 to 17,240,576 | .zip 15,703,374 to 12,583,557 |
| x86_64-pc-windows-msvc | 6,229,504 to 6,064,128 | 24,596,480 to 20,065,792 | .zip 16,469,940 to 13,365,072 |

The Linux packages were not built (Docker was not running).

### The version is the build time

Decided by the user (2026-10-28): no package, file name, plist or text shows the `version` of
`Cargo.toml` (it stays, cargo needs one). The version of OpenRB-338 is its UTC build time to the
minute in one form, `YYYY.MMDD.HHMM` (decided 2026-10-28, task-133), from `SOURCE_DATE_EPOCH`
(default now; `scripts/package.sh`, `package-dmg.sh` and `build-all.sh` export it once,
release.yml takes it from `prepare`). `scripts/version.sh` prints it, and every place below shows
the same string for one `SOURCE_DATE_EPOCH`:

| Where | Form | Example |
|---|---|---|
| `scripts/version.sh` | `YYYY.MMDD.HHMM` | `2026.1028.1930` |
| file names | `OpenRB-338-<version>-<target>.<ext>` | `OpenRB-338-2026.1028.1930-aarch64-apple-darwin.dmg` |
| About box (`crates/orb-ui/src/version.rs`, made by `build.rs`) | `<version> (<hash>)` | `2026.1028.1930 (b472847)` |
| `README.txt` of a package | `OpenRB-338 <version> (<target>)` | `OpenRB-338 2026.1028.1930 (x86_64-pc-windows-msvc)` |
| macOS `CFBundleShortVersionString` and `CFBundleVersion` (at most three integers) | `<version>` | `2026.1028.1930` |
| macOS `OpenRBBuildTime` (the one place with seconds) | `YYYY-MM-DD HH:MM:SS UTC` | `2026-10-28 19:30:00 UTC` |
| the release tag (task-113) | `v<version>` | `v2026.1028.1930` |

The hash in the About box is the short commit hash; `dev-` before it marks a build that is not of
main, `-dirty` after it a work tree with uncommitted changes to tracked files (`(unknown)` without
git).

Ordering: `MMDD` and `HHMM` are zero-padded, so a later build compares higher as text and
component by component (`2026.0930.2359 < 2026.1001.0000`). The seconds are dropped, so two
builds in one minute have one version. `MMDD` is at most 1231 and `HHMM` at most 2359, each
below 65535, as an App Store validation would need (`YYYY.MMDD.HHMMSS` would not).

`CFBundleVersion` is the time too, not a commit count: it orders builds across checkouts and
branches, and the .dmg's name carries it. Neither `orb` nor `OpenRB-338` has a `--version` flag,
so neither prints the Cargo version. Later packages (the Windows installers, the AppImages, the
draft release) name themselves the same way.

A release tag names its build: `v2026.1028.1930` is 2026-10-28 19:30:00 UTC, so
`SOURCE_DATE_EPOCH=$(scripts/version.sh --epoch v2026.1028.1930)` (1793215800, seconds 0) gives
every package of that release the version `2026.1028.1930`. The tag matches
`^v[0-9]{4}\.[0-9]{4}\.[0-9]{4}$`; `--epoch` fails for anything else and for a date that does not
exist (month 13, hour 25).

One time per build: the version comes from `SOURCE_DATE_EPOCH` alone, in the binary
(`build.rs`), the plist, the file names and the tag. A plain `cargo build` without it takes the
time of the build script's last run, so a bundle made from it with `scripts/macos-dev-app.sh`
(which has its own `SOURCE_DATE_EPOCH`, default now) can show a different version in its plist
than the About box. For a dev bundle that matters, build and wrap with the same variable
(`SOURCE_DATE_EPOCH=$(date +%s) cargo build --release -p orb-ui && SOURCE_DATE_EPOCH=...
scripts/macos-dev-app.sh`), or read the version from the About box.

### The binaries (task-296)

| Binary | Crate | Audio output | On Linux needs |
|---|---|---|---|
| `orb` | `orb-cli` | none (no `orb-player`, no cpal) | nothing audio: it renders, compares, converts and prints on a server, in a container or in CI |
| `orb-play` | `orb-play` | cpal, the default device | `libasound.so.2` to run, the ALSA headers (`libasound2-dev`) to build |
| `OpenRB-338` | `orb-ui` | cpal | the same |

`orb play ARGS...` runs the `orb-play` that sits in the same folder as the running `orb` (the
path of `std::env::current_exe`, symlinks resolved, `orb-play.exe` on Windows) with ARGS
unchanged and the standard streams inherited, and exits with its exit code. There is no PATH
lookup, so an `orb-play` of another version is never run. Without the file `orb` prints
`orb: error: orb play needs orb-play next to orb: <path> not found` and exits with code 3 (`orb`'s other codes:
0 success, 1 a failed song or output, 2 a usage error). Ctrl+C reaches both programs from the
terminal: `orb` ignores it and waits, `orb-play` stops and prints its exit line. Every package
carries both programs in one folder (the `.tar.gz` and `.zip`, the installer's folder, the
AppImage's `usr/bin`, the app's `Contents/MacOS`).

Building `orb` alone (`cargo build -p orb-cli`) needs no ALSA headers; building the workspace
(or `orb-play`, `orb-ui`, `orb-plugin`) does. `cargo tree -p orb-cli -i cpal` finds nothing, and
the CI job `orb without audio libraries` checks that on a runner where `libasound2-dev` is not
installed. `pages.yml` builds `-p orb-cli` only and installs no ALSA; `release.yml` installs it
for the Linux package job (which builds `orb-play`, the UI and the plugin) but not for the
AppImage job, whose `ui-art` step is built with `-p` and links no cpal.

### What may ship

Decided by the user (2026-10-28): the built-in kit `assets/Standard.rbm` (the "Standard
ReBirth" drum samples), embedded in both binaries, may ship in the public release packages:
the `.tar.gz`, the `.zip`, the `.dmg`, and the later installer and AppImages.

On Linux, `orb-play` and OpenRB-338 link `libasound.so.2` (ALSA, package `libasound2`), so even
`orb-play --help` fails without it; `orb` links no audio library (task-296) and runs without it. Crackling with `A buffer underrun or overrun occurred` many times a
second (issue #7, pipewire-alsa) means the device buffer is too small for the sound server's
cycle; the output asks for 2048 frames (`BUFFER_FRAMES`, crates/orb-player/src/output.rs). Report
the two lines `orb-play SONG.rbs --seconds 10` prints (the start line with `buffer ... requested,
first callback ... frames` and the exit line with the callback sizes; Ctrl+C prints it too), and
the sound server's quantum (`pw-top`). OpenRB-338's Options > Audio Output... window chooses the
driver, the device, the sample rate and the buffer size (from the device's minimum to 8192 frames, 2048 by default), and
shows the underrun count (docs/ui_spec.md section 18; the player side is `devices.rs`, `control.rs`
and `output.rs` of crates/orb-player); a larger buffer there is the fix for the crackle above. OpenRB-338 also loads X11 or Wayland and the GL or Vulkan
driver at run time (dlopen): on a bare Ubuntu 22.04 it needed `libxcursor1`, `libxrandr2`,
`libxi6`, `libegl1` and a driver (`mesa-vulkan-drivers` for software Vulkan, or
Mesa's OpenGL and EGL drivers, `libgl1-mesa-dri` and `libegl-mesa0`; see "The AppImage"; the
`.tar.gz` also needs `libxkbcommon-x11-0`, which the AppImage bundles). The most
recent glibc symbol the binaries use is `GLIBC_2.35` (OpenRB-338) and `GLIBC_2.34` (orb), on both
architectures, so the minimum is glibc 2.35. Both Linux packages were smoke-tested in
`ubuntu:22.04` containers (`orb --help`, `orb info` on a shipped song, and OpenRB-338
`--screenshot` under xvfb, which wrote a PNG), amd64 and arm64.

**WSLg (Windows' Linux GUI) drops OpenRB-338 with two windows open** (task-187, the user's test of
2026-11-19): under WSLg's Wayland compositor the app is disconnected (the connection is reset,
with no `wl_display.error`) on a focus change or when the second window closed. The second
window was task-187's Theme Viewer, the app's only other native window; task-267 removed it,
so the app no longer opens two windows. It did
not happen on a default Ubuntu desktop (GNOME's Mutter on Wayland) nor under X11 in WSLg, so it
is taken as a WSLg compositor bug and orb has no code for it. Workaround: run under X11 with an
empty `WAYLAND_DISPLAY` (`WAYLAND_DISPLAY= ./OpenRB-338`); the `.tar.gz` then needs
`libxkbcommon-x11-0` (above).

The Windows build of OpenRB-338 is a GUI-subsystem exe (task-111), see "The Windows installer".

## Scripts (`scripts/`)

| Script | Does |
|---|---|
| `scripts/build.sh TARGET` | builds `orb`, `orb-play` and `OpenRB-338` (profile `dist`) for the target into `dist/<target>/bin/` |
| `scripts/package.sh TARGET` | `build.sh`, then packs `dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-<target>.tar.gz|zip` (`SKIP_BUILD=1` packs the existing `bin/`) |
| `scripts/validate-plugin.sh [DIR]` | downloads the pinned pluginval and runs it on `OpenRB-338.vst3` in `DIR` (default `target/bundled`); exit 1 on a failure (below, "The plugin") |
| `scripts/wasm-check.sh` | renders the corpus natively and on wasm32-wasip1 under the pinned wasmtime and requires equal SHA-256s; exit 1 on a difference (below, "The wasm build") |
| `scripts/web-demo.sh [--serve [PORT]]` | builds the web player's worklet module and test page into `target/web-demo/` and serves it at `http://localhost:PORT/` (below, "The web player") |
| `scripts/build-web.sh [--index FILE] [--serve [PORT]]` | builds OpenRB-338 as a web page into `dist/web/` (with the collection index FILE) and serves it at `http://localhost:PORT/OpenRB-338/web/` (below, "The web page") |
| `scripts/build-all.sh [TARGET...]` | packages every target practical from this machine, and lists the skipped and failed ones |
| `scripts/package-dmg.sh` | `scripts/package-dmg.sh TARGET` (a macOS target) builds it, then `dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-<target>.dmg` (`SKIP_BUILD=1` uses the existing `bin/` folder) |
| `scripts/package-installer.sh TARGET` | `build.sh` for a Windows target, then `dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-<x64\|arm64>-setup.exe` with NSIS (`SKIP_BUILD=1` uses the existing `bin/`; `MAKENSIS` names makensis) |
| `scripts/installer/openrb.nsi`, `scripts/installer/path.ps1` | the installer's script, and the helper that edits the user's PATH |
| `scripts/package-appimage.sh TARGET` | `build.sh` for a Linux target, then `dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-<x86_64\|aarch64>.AppImage` with appimagetool (`SKIP_BUILD=1` uses the existing `bin/`) |
| `scripts/appimage-pack.sh TOOL APPDIR OUT` | runs appimagetool (called by `package-appimage.sh`, in the build image off Linux; unpacks the tool with `unsquashfs` where the AppImage cannot be exec-ed) |
| `scripts/appimage-smoke.sh APPIMAGE` | runs an AppImage in a stock `ubuntu:22.04` container: contents, no glibc bundled, `orb`, `--screenshot` under xvfb |
| `scripts/macos-app.sh OUT_DIR UI [CLI [PLAY]]` | makes `OUT_DIR/OpenRB-338.app` from the binaries (Info.plist, icon, ad-hoc signature) |
| `scripts/macos-dev-app.sh` | wraps `target/release/OpenRB-338` into `target/OpenRB-338.app` for everyday runs |
| `scripts/version.sh` | prints the version `YYYY.MMDD.HHMM` (the UTC build time from `SOURCE_DATE_EPOCH`, to the minute); `--time` the full time, `--epoch v2026.1028.1930` the `SOURCE_DATE_EPOCH` of a release tag |
| `scripts/release-env.sh` | prints the build environment all packages of a release share (`SOURCE_DATE_EPOCH`, `ORB_BUILD_BRANCH`) |
| `scripts/docker/linux-build.Dockerfile` | the Linux build image (Ubuntu 22.04, build tools, ALSA headers) |

`dist/` is git-ignored. The later packaging scripts take `dist/<target>/bin/` as their input.

`DIST` (default `<checkout>/dist`) sets the output folder of `build.sh` and the packaging scripts.
`build.sh` creates it and makes it absolute. A Docker build (Linux targets on a macOS or Windows
host, or on a Linux host of the other architecture) mounts a `DIST` outside the checkout into the container at the same path, so the binaries land
on the host; after `docker run` the script checks that `orb` and `OpenRB-338` are in
`<DIST>/<target>/bin/` and exits 1 with a message if not, printing `built ...` only then
(task-142).

The version string (Help > About, task-102) is made by `crates/orb-ui/build.rs` from two
environment variables that the scripts pass through, including into Docker: `SOURCE_DATE_EPOCH`
(the build time; default now) and `ORB_BUILD_BRANCH` (`main` makes the hash the main form; a
tag's detached HEAD needs it). Example: `SOURCE_DATE_EPOCH=1793181022 ORB_BUILD_BRANCH=main
scripts/package.sh aarch64-apple-darwin`.

### What each host builds

| Host | Builds | How |
|---|---|---|
| macOS (this Mac, arm64) | `aarch64-apple-darwin`, `x86_64-apple-darwin` | `cargo build --target` (Apple's linker cross-links both) |
| | both Windows targets | `cargo xwin` |
| | both Linux targets | Docker (`--platform linux/arm64` is native on Apple silicon; `linux/amd64` is emulated and slow) |
| Linux | its own architecture | `cargo build`; the other architecture through Docker with qemu emulation (slow; a runner is easier) |
| Windows | its own architecture, and the other Windows one | `cargo build` in Git Bash |

`scripts/build-all.sh` skips what is not practical here and says why: Linux without a running
Docker, Windows without `cargo-xwin`, macOS off a Mac. What cannot be cross-built from a Mac:
the Linux binaries (cpal links `libasound`, so ALSA headers and a Linux linker are needed:
hence Docker; cargo-zigbuild does not help for the ALSA part) and the macOS binaries off macOS
(they need Apple's SDK). Windows cross-builds without Windows because `cargo-xwin` downloads the
Microsoft CRT and SDK (accepting Microsoft's license, `XWIN_ACCEPT_LICENSE=1`, which the script
sets) into the cargo-xwin cache, `~/Library/Caches/cargo-xwin` on macOS (`~/.cache/cargo-xwin`
on Linux).

### Installing the tools (this Mac)

These are the commands that were run (Homebrew and rustup; nothing else is changed):

```sh
brew install llvm             # clang-cl, lld-link and llvm-lib, for the C parts of the Windows builds
brew install actionlint shellcheck   # to check the workflows and the scripts
brew install makensis         # NSIS 3.13, for the Windows installers (task-111)
brew install sevenzip         # `7zz l setup.exe` lists an installer's files (the check below)
cargo install cargo-xwin --locked
rustup target add --toolchain 1.99.1 x86_64-apple-darwin x86_64-pc-windows-msvc aarch64-pc-windows-msvc
```

`build.sh` adds the target of the build itself (`rustup target add`), so the last line is only a
way to fetch them ahead. `clang-cl` must be on `PATH` (Homebrew's `/opt/homebrew/opt/llvm/bin`;
Swift's toolchain also provides one). Docker Desktop must be running for the Linux builds; the
scripts do not start it. The Windows C build sets `CL=-Wno-incompatible-pointer-types`: the
vendored libvorbis (`aotuv_lancer_vorbis_sys`) passes a `float *` to `_mm_prefetch`, which MSVC's
`cl` accepts with a warning and clang-cl 21 and newer rejects (cargo-xwin overwrites `CFLAGS_*`
and `CC_*`, so the variable `CL`, which clang-cl reads itself, is the way in). The same Homebrew
LLVM gives `llvm-rc`, which compiles the exe's icon and version resource when cross-building for
Windows (below); `llvm-readobj` (also there) reads the result back.

### Docker (Linux builds off Linux)

`build.sh` builds the image `openrb-linux-build:<arch>` and runs itself inside it with the
checkout mounted at its own path (and the git common dir read-only, for a worktree's `.git`
file, so the version string has its hash). The Rust toolchain pinned in `rust-toolchain.toml`,
the cargo registry and the target dir are in the named volumes `openrb-rustup-<arch>`,
`openrb-cargo-<arch>` and `openrb-target-<arch>`, so a second run is incremental.
`docker volume rm` them to start clean.

## Environment variables

Every variable of the project has the prefix `ORB_` (task-068; the CLI is `orb`). The old `RB_`
and `OPENRB_` names are not read any more and have no deprecated alias.

| Variable | Read by | Meaning | Old name |
|---|---|---|---|
| `ORB_CD_ISO` | `orb-testkit` (the gated tests; the `orb` commands take the image as `--iso`) | the ReBirth 2.01 CD image; the tests skip when it is unset | `RB_CD_ISO` |
| `ORB_THIRDPARTY_MODS_DIR` | `orb-testkit` | the user's folder of RECRYPTED third-party mods, read in place | `RB_THIRDPARTY_MODS_DIR` |
| `ORB_THIRDPARTY_SONGS_DIR` | `orb-testkit` | the user's folder of songs, read in place | `RB_THIRDPARTY_SONGS_DIR` |
| `ORB_MOD_DIR` | `orb render`, `compare`, `play`, `info`; OpenRB-338 | the folder of recrypted `.rbm` mods (`--mod-dir` wins) | `RB_MOD_DIR` |
| `ORB_RB20FUL` | `orb mod recrypt` | the path of `RB20FUL.DAT` (`--rb20ful` wins); also the default of `tools/rbcorpus.py` | `RB_RB20FUL` |
| `ORB_UI_CONFIG` | OpenRB-338 | the settings file to use instead of `OpenRB-338/OpenRB-338.toml` in the configuration folder (and instead of portable mode) | `RB_UI_CONFIG` |
| `ORB_UI_LOG_DIR` | OpenRB-338 (`crates/orb-ui/src/crash.rs`, task-157) | the folder of the crash logs instead of the platform's (below); tests set it | none |
| `ORB_UI_NO_CRASH_DIALOG` | OpenRB-338 | any non-empty value except `0` turns off the native box after a panic (the log and stderr stay); tests set `1` | none |
| `ORB_LOGO_T` | OpenRB-338 | seconds: freezes the logo's startup animation at that time (pictures; task-114, `crates/orb-ui/src/logo_anim.rs`) | none |
| `ORB_GPU_INFO` | OpenRB-338 | `1` prints the renderer (`renderer: wgpu` or `renderer: glow`), then the graphics adapter wgpu chose (`gpu: BACKEND TYPE NAME`, read by `scripts/appimage-smoke.sh`) or OpenGL's vendor, renderer and version (`gl: ...`); "The window's renderer" below | `OPENRB_GPU_INFO` |
| `ORB_RENDERER` | OpenRB-338 (`renderers` in `crates/orb-ui/src/main.rs`, task-328) | `wgpu` or `glow` (also `gl`, `opengl`; any case): only that renderer is tried; unset or empty: wgpu, then OpenGL (glow) when wgpu cannot start; anything else prints a warning and uses the default ("The window's renderer" below) | none |
| `ORB_UI_FRAME_STATS` | OpenRB-338 (`FrameStats`, `crates/orb-ui/src/app.rs`, task-153) | `1` prints, every 2 s of frames, the frames drawn per second and eframe's mean CPU time of a frame | none |
| `ORB_UI_START_STATS` | OpenRB-338 (`start_stats`, `crates/orb-ui/src/app.rs`, task-179) | `1` prints the ms from the process's start to the first complete frame, and to every end of a background rasterizing at full resolution | none |
| `ORB_PLUGIN_SIZE_LOG` | the plugin (`editor::size_log`, `crates/orb-plugin/src/editor.rs`, task-234) | a file to which the editor appends the host's size calls (`adjust_size`/`checkSizeConstraint`, `set_size`/`onSize`, `size`/`getSize`, `resize_hint`/`canResize`, `set_parent`), egui's `resized` and the size requests, with ms; unset: no log (docs/plugin.md section 10) | none |
| `ORB_REAPER` | `crates/orb-plugin/tests/reaper.rs` (task-244) | the REAPER executable (`/Applications/REAPER.app/Contents/MacOS/REAPER`): runs the REAPER render test, which skips when it is unset (docs/plugin.md 7.1) | none |
| `ORB_PLUGIN_LOG` | the plugin (`crates/orb-plugin/src/plugin_log.rs`, task-260) | a file to which the plugin appends its diagnostic log, or `stderr`: each activation's `loaded from` line (the plugin library that runs, the rate; the REAPER test sets the variable to check which copy REAPER loaded, task-244), wgpu's adapters, surface and errors, panics, the editor's frames and, on X11, the Present probe; unset or empty: on only when `plugin.log` exists in the `ORB_UI_LOG_DIR`/platform log folder (docs/plugin.md section 10) | `ORB_PLUGIN_LOAD_LOG` (task-244, folded in by task-260) |
| `ORB_PLUGIN_LOG_LEVEL` | the plugin (`plugin_log::level_for`, task-260) | `debug`: the plugin log takes wgpu's and egui-wgpu's DEBUG records too (instance, adapters, swapchain, shaders; thousands of lines per editor); unset or anything else: INFO and above for them (docs/plugin.md section 10) | none |
| `ORB_BUILD_BRANCH` | `crates/orb-ui/build.rs`, `scripts/release-env.sh`, `scripts/build.sh` (passed into Docker), `release.yml` | `main` or `other`: makes the About box's hash the main form | `RB_BUILD_BRANCH` |
| `ORB_UI_VERSION` | set by `crates/orb-ui/build.rs` for rustc (`env!`), never by hand | the version string of the About box | `RB_UI_VERSION` |
| `ORB_APPIMAGE_EMULATED` | `scripts/package-appimage.sh`, `appimage-pack.sh`, `appimage-smoke.sh` | `1` on an x86_64 AppImage built or checked on a Mac (local only) | `OPENRB_APPIMAGE_EMULATED` |
| `ORB_PYTHON` | `tests/common/python.rs` (the tests that run `tools/*.py`) | the Python 3 program or command | `RB_PYTHON` |
| `ORB_LIVE_OUT` | `orb-player`'s `live_messages` test | an output folder for the session files rbhost replays | `RB_LIVE_OUT` |
| `ORB_REBIRTH_DLL` | `tools/gen_static_tables.py` | the path of `ReBirth.dll` | `RB_REBIRTH_DLL` |

Removed instead of renamed, because nothing reads them: `RB_RBM_DIR` (the deprecated alias of
`RB_MOD_DIR`), `RB_STANDARD_MOD` (the standard-mod lookup went with task-067; until task-068 one test
still set it, to check that it is ignored), `RB_MOD_ORIG_DIR`, `RB_CD_REBIRTH_EXE` and `RB_THIRDPARTY_DIR`
(named in old notes only). Not renamed: `RBM_TEST_DAT` and `RBM_TEST_MODS` (a cargo test sets them
for `tools/rbm_test.py` only; `RBM` is the mod format), and the variables of other tools
(`SOURCE_DATE_EPOCH`, `GITHUB_REF_NAME`, `WGPU_BACKEND`; wgpu's `WGPU_BACKEND` and
`WGPU_POWER_PREF` choose the standalone app's backends, below, and the plugin editor's adapter,
docs/plugin.md section 10, task-260). The settings folder is `OpenRB-338`
(`OpenRB-338/OpenRB-338.toml`, renamed from `ui.toml` in task-289, which is copied to the new name once when only it exists and is never changed; the portable Windows zip below); settings of the old `rb/` folder are not carried over (no migration).

## ASIO on Windows x86_64 (task-193, GitHub issue 12)

The x86_64 Windows build can play through ASIO drivers (Options > Audio Output..., Driver:
ASIO). The original ReBirth 2.01 had no ASIO (docs/export_state.md 2.1); this is an addition.
ASIO is a trademark and software of Steinberg Media Technologies GmbH.

- **What builds it.** `crates/orb-player/Cargo.toml` turns on cpal's `asio` feature for
  `cfg(all(windows, target_arch = "x86_64"))` only, so macOS, Linux and Windows arm64 builds are
  unchanged (a Windows arm64 process cannot load x64 ASIO drivers anyway; the x64 package runs
  there under emulation). The feature builds `asio-sys`, whose `build.rs` compiles the SDK's
  `.cpp` files with `cc` and generates the Rust bindings with bindgen.
- **The SDK.** A minimal subset of ASIO SDK 2.3.4, unmodified, is vendored in
  `third_party/asiosdk/` (its README has the version, the zip's URL and SHA-256, and the file
  list); `.cargo/config.toml` sets `CPAL_ASIO_DIR` to it (`[env]`, relative), so nothing is
  downloaded at build time. The SDK is used under its GPL Version 3 option (task-192). The
  `asio-sys` build compiles every `.cpp` of `common/`, `host/` and `host/pc/` it finds and no
  driver-side file is needed.
- **What to install.** LLVM, for bindgen's libclang: `LIBCLANG_PATH` names the folder of
  `libclang.dll` (the `windows-latest` runner has LLVM in `C:\Program Files\LLVM\bin`;
  `scripts/install-llvm-windows.sh` installs it with Chocolatey when it is missing and sets
  `LIBCLANG_PATH` in `GITHUB_ENV`; `ci.yml` and `release.yml` run it on the x86_64 Windows
  jobs). MSVC's headers and libraries come from the Visual Studio of the machine, or from
  cargo-xwin.
- **Cross builds.** `cargo xwin` builds it too (checked 2026-11-24 on this Mac: bindgen finds
  the xwin SDK headers, the C++ compiles with clang-cl and `cargo xwin clippy`, `cargo xwin build
  --profile dist` and `scripts/package.sh x86_64-pc-windows-msvc` pass), with one catch:
  `asio-sys`'s `build.rs` searches for `vcvarsall.bat` unless the variable `VCINSTALLDIR` is set,
  also when the host is not Windows. `scripts/build.sh` sets it (to `/xwin`; any value does)
  for the xwin build. Run `cargo xwin clippy` by hand with
  `VCINSTALLDIR=/xwin CL=-Wno-incompatible-pointer-types XWIN_ACCEPT_LICENSE=1`.
- **Notices.** The x86_64 Windows zip carries `THIRD-PARTY-NOTICES.txt`, and the installer
  installs it next to `LICENSE.txt` (`scripts/asio-notices.sh` writes it): the trademark line,
  the SDK's `LICENSE.txt` and the BSD notice of the SDK's host helpers. The README of the
  package and README.md carry the trademark line; the Audio Output window does not (the
  user sees none in REAPER or Ableton, 2026-11-24). No ASIO logo is
  used and "ASIO" is in no product name.
- **In the program.** ASIO is a driver of the Audio Output window, after the platform's
  default (WASAPI): "System default" and the automatic choice never mean ASIO, and ASIO has no
  system default to follow, so the first ASIO driver stands for it. The buffer row reads "Set in
  the driver's own control panel" and the program asks for no size; the window shows the size
  the driver granted. There is no "Driver Settings..." button: neither cpal nor asio-sys exposes
  `ASIOControlPanel` (asio-sys 0.4.0 allowlists only the calls cpal needs). cpal enumerates
  the ASIO devices by loading each driver in turn, and ASIO loads one driver at a time, so
  while a stream holds a driver the window lists the devices of the last enumeration
  (`orb_player::devices::all_devices`). A driver that fails to open (busy, or it refuses the
  rate) shows the error box and the output falls back to the defaults, as for any driver.
- **ASIO4ALL hangs the process at exit when its panel is open (round 2, 2026-11-24).** The user
  closed OpenRB-338 with ASIO4ALL's configuration window open (opened from the driver's own tray
  icon, which lives in our process); the window went, the process stayed, "Not Responding", with
  only the input-method window `CicMarshalWnd`. A minidump of it (`MiniDumpWriteDump` from a
  PowerShell script, then a stack read by hand on the Mac, the exe being stripped) shows one
  thread left, the main thread, in the process's exit: `kernel32!ExitProcess` >
  `ntdll!RtlExitUserProcess` > `LdrShutdownProcess` (the `DLL_PROCESS_DETACH` calls) >
  `asio4all64.dll` (offsets 0xd6b8, 0xc77c, 0x1f1d0, v2.22 of 2026-07-23) > `KERNELBASE!Sleep`
  > `ntdll!ZwDelayExecution`. The driver's `DllMain` sleeps in a wait loop for a thread of its
  own (the panel's UI thread); `ExitProcess` has killed every other thread before it calls the
  detach routines, so the wait never ends. It is the driver's behavior, not cpal's or ours, and
  our stream is already stopped by then (the exit is the only place it shows). The fix:
  `orb_ui::crash::terminate_if_asio_was_used` ends the process with `TerminateProcess` (no DLL
  detach) when the process made the ASIO host (`orb_player::devices::asio_was_used`). `main`
  calls it once `run_native` has returned: the window is closed, the settings are saved and
  the player has stopped, because `App` and its `Controller` (the stream) are dropped inside
  `run_native`. Every other exit goes through `orb_ui::crash::end_process`, which calls it
  after the caller's own work: the start error message, the screenshot, and the panic hook,
  after the crash log is written and flushed. A process without ASIO ends as before. The
  help and usage exits of `main` run before any host is made. Not
  reproduced on the test machine before the fix: with ASIO4ALL's panel opened by
  `a4apanel.exe` (a separate process, which connects to the driver in ours) the app closed
  cleanly, so the hang needs the panel the driver itself opens in our process (its tray icon),
  which could not be clicked remotely; the user re-tests.
- **Checked** on the Windows test machine with FlexASIO (task-193 notes): the window lists ASIO,
  the song plays through it, the rate choice works (resampled) and a missing ASIO device falls back to System default with a note; a busy driver could not be provoked (FlexASIO shares), so that fallback is task-191's open_chain, not seen with ASIO. The user's own runs: FlexASIO audible directly and over RDP; ASIO4ALL silent over an HDMI output (an ASIO4ALL limit), and the exit with its panel open, re-tested.

## The portable Windows zip (task-289, GitHub issue 19; the marker file, task-295)

The Windows `.zip` of `scripts/package.sh` unpacks to one folder with `OpenRB-338.exe`,
`orb.exe`, the plugin as the single file `OpenRB-338.vst3` (the binary of the bundle,
which Windows hosts accept as it is), `OpenRB-338.portable` (the marker, a one-line text),
`LICENSE` and `README.txt`; the README explains it. There is no `OpenRB-338.toml` in the zip, so
unzipping a new version over an old folder never touches the settings. The marker turns
portable mode on (Windows only, the
standalone app and the plugin; `crates/orb-ui/src/portable.rs`, `settings.rs`):
- the app looks for `OpenRB-338.portable` in the folder of its exe; the plugin in the folder that
  holds its `.vst3` file, or, for the installer's bundle form, holds the bundle (never inside
  it), found from the plugin binary's own path
  (`GetModuleHandleExW` with the address of a function of orb-ui, then `GetModuleFileNameW`; the
  plugin links orb-ui in, so the same code finds the exe's folder in the app). The host must be
  pointed at that folder (its custom VST3 path) for the plugin to be portable; a copy in a
  plugin folder (the installer's `%COMMONPROGRAMFILES%\VST3`) has no marker beside it and is
  per-user as before. App and plugin in one folder share the one `OpenRB-338.toml`;
- marker present (its content is ignored, it may be empty): the settings are the local
  `OpenRB-338.toml`. Present, it is used as it is, read and written there, the per-user file
  never touched; absent (the first start), the per-user settings (with the `ui.toml` fallback)
  are written into it at the start, and it is used from then on; a file that does not parse is
  an error box and the defaults, never a fallback. Marker absent: the per-user file, even when
  a local `OpenRB-338.toml` exists (it is ignored, not deleted);
- the crash logs, the plugin's log and its switch file `plugin.log` are in `logs\` there;
- a folder that cannot be written (Program Files): the settings as read are used, the status
  line says once `Settings cannot be saved in <folder>: <reason>`, and nothing goes per-user;
- every save goes through a temporary file and a rename, so the file is never half written;
- upgrade: unzip the new zip over the folder; the settings in `OpenRB-338.toml` stay;
- off: delete `OpenRB-338.portable`, and move `OpenRB-338.toml` to
  `%APPDATA%\OpenRB-338\`, replacing the one there, to keep the settings; on: create the marker
  next to the exe. macOS and Linux never look for one.

The files the app and plugin write outside the settings and the logs are the system temporary
folder's `OpenRB-338\clips` and `mods` (drag-out clips and a mod's unpacked copy, the plugin) and
the drag's temporary file; they stay there in portable mode too, as temporary files that need a
writable place whatever the folder is.

## The window's renderer (task-328)

The standalone app draws its window with eframe's wgpu renderer (egui-wgpu: Metal on macOS,
DX12 on Windows, Vulkan or OpenGL through EGL on Linux; the backends above). When wgpu cannot
start, it opens the window again with eframe's OpenGL renderer, glow (egui_glow; glutin makes
the context: CGL on macOS, WGL on Windows, GLX or EGL on Linux). Why: a MacBook Air on macOS 11
Big Sur (the oldest macOS supported; the model is likely a 2013 or 2014 Air with Intel HD
Graphics 5000, a guess) showed only "OpenRB-338 could not open its window: WGPU error: Parent
device is lost" with v2026.1126. That text is wgpu-core's `DeviceError::Lost`, which wgpu-core
also gives for an unexpected Metal error while the device is created (`DeviceError::from_hal`);
wgpu has no GL backend on macOS without ANGLE, so `WGPU_BACKEND` could not help there.

- **Order.** wgpu first on every desktop system, then glow: wgpu stays the renderer wherever it
  works (Windows and Linux too), glow is only the fallback. `main.rs` `DEFAULT_RENDERERS`.
- **Which errors retry.** Any `eframe::Error::Wgpu` (no adapter, no surface, the device lost,
  ...) before eframe made the app (`retries`): eframe calls the app creator after the painter
  is up, so the app (the player, the song) still waits in a cell the attempts share. An error
  after the app was made (the window ran) or any other error (winit, the app's own) does not
  retry. eframe keeps its winit event loop in a thread local (`run_and_return`, the default),
  so the second `run_native` in the same process works; the failed window is dropped with the
  error. The retry prints `OpenRB-338: the wgpu renderer could not open the window (ERROR);
  trying OpenGL (glow)` on stderr.
- **When both fail**, one box (and stderr) says "OpenRB-338 could not open its window." with
  each renderer's error ("With wgpu: ...", "With OpenGL (glow): ..."), the `WGPU_BACKEND`
  hint when wgpu found no adapter or surface, and a line on `ORB_RENDERER`.
- **`ORB_RENDERER=wgpu` or `glow`** tries that renderer only (testing and support; the box then
  has its one error, as before). `ORB_GPU_INFO=1` prints `renderer: wgpu` or `renderer: glow`
  and the adapter (`gpu: ...`) or OpenGL's strings (`gl: Apple, Apple M1 Pro, 4.1 Metal -
  89.4` on this Mac).
- **Making wgpu fail on purpose** (to run the fallback on a machine where wgpu works): a
  backend the machine lacks, e.g. `WGPU_BACKEND=vulkan` on macOS (wgpu: "Failed to create
  surface for any enabled backend"), `WGPU_BACKEND=metal` on Windows or Linux.
- **OpenGL on macOS** is a 4.1 or 3.2 core profile: glutin's CGL config asks for
  `NSOpenGLProfileVersion4_1Core`, then 3.2 core, then legacy; egui_glow reads the GLSL version
  and uses `#version 140` for GLSL 1.40 and newer, which a core profile accepts. Apple silicon
  runs the same CGL path (OpenGL over Metal).
- **Only the standalone app.** The `glow` feature is on in `crates/orb-ui/Cargo.toml`'s
  non-wasm32 dependencies: the web page keeps wgpu alone, and the plugin takes `orb-ui` without
  `app` and links no eframe (its editor is egui-baseview with wgpu, docs/plugin.md).

Checked on this Mac (M1 Pro, macOS 15, 2026-11-28; release build, `--demo --size 624x510
--ppp 2 --screenshot`, `ORB_LOGO_T=10`): with nothing forced wgpu draws; with
`WGPU_BACKEND=vulkan` the window opens under glow; with `ORB_RENDERER=wgpu
WGPU_BACKEND=vulkan` the box comes. The screenshots (1248x1064) under glow against wgpu: the
modern skin differs in 60,006 of 1,327,872 pixels by at most 2 of 255 (antialiased edges of the
parts: blending rounds differently), the classic skin in 497 pixels by at most 1; two wgpu runs
are identical. Text, the menu bar and HiDPI (ppp 2) look the same. The window icon is set in
the viewport (winit), not by the renderer; macOS shows the bundle's icon in the Dock either way.

| Measure (this Mac) | wgpu | glow |
|---|---|---|
| first complete frame, modern skin, 3 runs (`ORB_UI_START_STATS`) | 315, 238, 224 ms | 456, 231, 255 ms (forced); 282, 276, 261 ms (fallback, after the failed wgpu attempt) |
| first complete frame, classic skin, 3 runs | 126, 124, 113 ms | 138, 150, 141 ms (forced); 174, 147, 139 ms (fallback) |
| CPU per frame playing `Calm.rbs`, modern (`ORB_UI_FRAME_STATS`, 29.2 frames/s) | 1.08 to 1.19 ms | 1.37 to 1.45 ms |
| CPU per frame playing, classic | 0.76 to 0.85 ms | 0.71 to 0.79 ms |

## Developer options hidden from the help (task-137)

The end user sees `orb --help` and `OpenRB-338 --help` without the options meant for development,
tests and pictures. They are hidden, not removed: no variable or feature switches them on, they
work as ever.

| Program | Hidden item | Use |
|---|---|---|
| `orb` | `orb compare` (`--help` of it works) | renders songs and compares them with the references (the corpus, docs in AGENTS.md) |
| `OpenRB-338` | `--demo` | the panel in a lively state, with no player (pictures; `scripts/appimage-smoke.sh`) |
| | `--size WxH` | opens the window, not maximized, with that inner panel size in points (624x510 is native) |
| | `--ppp S` | overrides the pixel density |
| | `--browse open\|save\|export\|mod` | starts with the file browser open for that mode |
| | `--about` | starts with the About window open (task-115) |
| | `--audio` | starts with Options > Audio Output's window open (task-191) |
| | `--midi` | starts with Options > MIDI Input's window open (task-373) |
| | `--midi-map` | starts with Help > Standard MIDI Mapping's window open (task-373) |
| | `--info` | starts with File > Info's Song Information window open (task-117) |
| | `--screenshot OUT.png` | saves the window to a PNG after a few frames and quits |
| | `--debug-panic` / `--debug-panic-window` / `--debug-panic-thread` | panic on purpose: at the start (no display needed), once the window is up, on another thread half a second later (the crash hook, task-157) |
| | `--play` | presses Play once the song is open (CPU measurements of the playing panel, task-153) |
| | `ORB_LOGO_T=SECONDS` (variable) | freezes the logo's startup animation (task-114) at that time, on the panel and in About, for pictures of a moment |
| | `ORB_UI_FRAME_STATS=1` (variable) | prints the frame rate and the CPU time per frame every 2 s (task-153) |
| | `ORB_RENDERER=wgpu\|glow` (variable) | tries that renderer only (task-328, "The window's renderer") |
| | `ORB_UI_START_STATS=1` (variable) | prints when the first complete frame was drawn and when the parts reached their full resolution, in ms since the start (task-179) |

`OpenRB-338 --help` (also `-h`) prints `usage: OpenRB-338 [SONG]` and exits 0; a bad option or
value prints the same and exits 2. `SONG` (one, a path with spaces is one argument) is an RBS 4.x
or ReBirth 1.x song; one that does not open starts the app on a new song with the error in the
message box, as File > Open reports it. An argument `-psn_...` (Finder on old macOS) is ignored.
The parser is `parse_args` in `crates/orb-ui/src/main.rs` (unit tests there and in
`crates/orb-ui/tests/cli_args.rs`); `orb`'s is the clap definition in `crates/orb-cli/src/main.rs`
(`hide = true` on `Compare`; `crates/orb-cli/tests/compare.rs`).

## The crash log, for bug reports (task-157)

A panic in OpenRB-338 (any thread) shows a native box and writes `crash-YYYYMMDD-HHMMSS.log`
(version, OS, thread, message, location, backtrace; the newest 20 are kept) to
`~/Library/Logs/OpenRB-338/` (macOS), `%LOCALAPPDATA%\OpenRB-338\logs\` (Windows) or
`$XDG_STATE_HOME/OpenRB-338/` (`~/.local/state/OpenRB-338/`, Linux). Ask for that file with a
bug report. The box comes from the crate `rfd` 0.17 (MIT, GPL-3.0 compatible) with no default
features: it links no system library on any target (macOS AppKit and Windows come with the
system; on Linux `zenity` runs the box at run time, so with no zenity only the log and stderr
happen), so the Docker image needs nothing new. Checked on 2026-10-30 (task-157): `scripts/build.sh`
built `OpenRB-338` and `orb` in the Docker image for `x86_64-unknown-linux-gnu` and
`aarch64-unknown-linux-gnu` (the image unchanged, `--locked`); `cargo xwin check -p orb-ui` passed
for both Windows targets (x86_64 with the `CL` variable above, which the scripts set); `cargo
check -p orb-ui` passed for `x86_64-apple-darwin`, and the host build is `aarch64-apple-darwin`.
Not run: the packages (`scripts/package.sh`) and the CI matrix. Details: docs/ui_spec.md 18.0.1.

## The test profile (task-205)

`cargo test` builds with `[profile.test]` of the workspace `Cargo.toml`: `opt-level = 3` and
`debug = "line-tables-only"`. The profile inherits `debug-assertions` and `overflow-checks` from
`dev`, so both stay on (a test sees `cfg!(debug_assertions)` true; `cargo test -v` shows
`-C debug-assertions=on` next to `-C opt-level=3`, and no `-C overflow-checks` flag, because
rustc's default for overflow checks follows debug assertions). The output stays
in `target/debug`, so `crates/orb-plugin/tests/exports.rs` (it builds the plugin with a nested
`cargo build`, the dev profile, and loads `target/debug/...`) is unchanged and correct; under
`cargo test --release` the same test builds and loads the release library.

- Units: in a clean `cargo test -v --workspace` 401 of the 495 rustc runs are at opt-level 3: every
  workspace crate, every test binary and every runtime dependency (sha2, the engine's and the
  UI's libraries). The rest are the host-side units (build scripts, proc macros and their
  dependencies: syn, quote, ...), which cargo builds with the `build-override` settings
  (opt-level 0); they are small and optimizing them would only lengthen the clean build, so no
  `[profile.dev.package."*"]` entry is needed. (`[profile.dev.package.sha2]` stays for `cargo
  build`, `cargo run` and `cargo check`, which keep the dev profile.)
- Bit-exactness: the engine's floats do not depend on opt-level (Rust does not contract or
  reorder float operations); the corpus tests (corpus_golden, corpus_mods, export_equal) pass in
  this profile, with `ORB_CD_ISO` set and unset.
- No test branches on `debug_assertions` any more. The workloads that were reduced or ignored in
  an unoptimized build (the 3 shipped-song tests of corpus_mods, the shipped songs of
  corpus_golden, 164 instead of 10 export_equal entries, 400 instead of 40 merge cases, 200
  instead of 2 frame_cost runs) always run in full: 2, 2, 3.4, 4 and 0.3 s. No `ORB_FULL_TESTS`
  variable is needed.
- Times (this Mac, 10 cores, with other agents' builds running, so only the ratios mean much;
  `cargo test --workspace --no-fail-fast`, `ORB_CD_ISO` unset): clean 7m32s before, 3m14s after;
  after a change in orb-engine 5m17s before, 1m56s after; nothing changed 4m37s before, 1m17s
  after (the test run itself: menu.rs 85 s before, 10 s after). With `ORB_CD_ISO` set, the
  corpus tests included: 1m27s after. With `ORB_CD_ISO` unset the corpus tests that need the
  image (corpus_mods, ...) report `ok` after a message on stderr, not `ignored`, as they skip
  themselves. The third-party run (`cargo test -p orb-cli --test thirdparty`) needs no
  `--release` any more: the test profile is optimized.
- The timing measurements marked `#[ignore]` (`merge_timing`, `part_cost`, ...) still say
  `cargo test --release`: their numbers are for the release profile.

## The wasm build (task-169)

The web version (m-6) runs the engine in an AudioWorklet as its own wasm instance (task-170), so
orb-engine, rbs and rbm build for `wasm32-unknown-unknown` on the pinned stable toolchain:

    cargo build --locked --target wasm32-unknown-unknown -p orb-engine -p rbs -p rbm

`rust-toolchain.toml` lists the targets `wasm32-unknown-unknown` and `wasm32-wasip1`, so rustup
installs them with the toolchain (an older install: `rustup target add wasm32-unknown-unknown
wasm32-wasip1`). The three crates' normal dependencies on wasm are libm, sha2 (with digest,
block-buffer, crypto-common, generic-array, typenum, cfg-if) and toml (serde_core, winnow,
toml_parser, toml_writer, toml_datetime, serde_spanned): pure Rust, no getrandom, no C code
(`cargo tree --target wasm32-unknown-unknown -e normal,build -p rbm`). Their library code uses no
`std::fs`, threads or time (only their tests do); the two `HashMap`/`HashSet` of rbm (`pack.rs`,
`recrypt.rs`) are only looked up, never iterated, so their hash keys do not matter.

**The wasm-vs-native check.** `scripts/wasm-check.sh` (macOS and Linux, x86_64 or aarch64)
renders the reference corpus with `crates/orb-wasm-check` twice: built natively, and built for
`wasm32-wasip1` and run under wasmtime (reading the songs and the mods through WASI preopens).
The program prints one line per entry of `tests/refs/manifest.json` (`SET/NAME FRAMES SHA256
equal|DIFF`, the last word against the entry's `wav_sha256`), renders as `corpus_golden.rs` and
`corpus_mods.rs` do (a fresh engine per song, every device, the built-in kit or the entry's
recrypted mod), in parallel natively and one song after another on wasm (no threads). The script
requires the two outputs to be identical and every line `equal`; exit 1 otherwise.

- The sets: `diag`, `app` and `shipped` (176 songs, the built-in kit, no external input). With
  `ORB_CD_ISO` set also `mod` and `modapp` (11 songs): the script recrypts the CD's four shipped
  mods into a temporary folder (`orb mod recrypt --iso`) first.
- wasmtime: no install. The script downloads the pinned release (wasmtime 51.0.0, the asset of
  the host, checked against its SHA-256 from the release's digests) into
  `target/wasmtime-v51.0.0/` and reuses it on the next run. A new version is an edit of the
  script's version and four checksums.
- Measured on this Mac (M-series, 10 cores; 2026-11-27): 164 songs, native 2 s, wasm 9 s; with
  `ORB_CD_ISO`, 175 songs, native 3 s, wasm 15 s. All equal to native and to the manifest.
- CI: the job `wasm` of `ci.yml` (below).

## The web player (task-171)

The web audio path is described in `docs/web.md`. What builds it:

- `orb-player` builds for `wasm32-unknown-unknown` (cpal and its modules `output`, `devices`
  and `control` are native only). Its feature `web` (wasm32 only) adds the browser glue,
  `orb_player::web`, with `wasm-bindgen` 0.2.129, `wasm-bindgen-futures` 0.4.79, `js-sys` and
  `web-sys` 0.3.106, pinned with `=` to the versions of `Cargo.lock`.
- `crates/orb-worklet`: the AudioWorklet's module, a plain wasm module with a C ABI that imports
  nothing (built without the feature `web`; no wasm-bindgen step).
- `crates/orb-web-demo`: the test page's module (wasm-bindgen) and `index.html`.
- `scripts/web-demo.sh [--serve [PORT]]` builds both in release, in two cargo runs (one run
  would unify the feature `web` into the worklet's module), runs wasm-bindgen on the page's
  module into `target/web-demo/` and with `--serve` serves that folder at
  `http://localhost:PORT/` (default 8338) with `python3 -m http.server`.
- **wasm-bindgen-cli** must be the version of the lockfile's `wasm-bindgen`, 0.2.129: `cargo
  install wasm-bindgen-cli --version 0.2.129 --locked` (per user, into `~/.cargo/bin`). The
  script checks the version. A `cargo update` of wasm-bindgen is an edit of the `=` pins in
  `crates/orb-player/Cargo.toml` and `crates/orb-web-demo/Cargo.toml`, of the script and of this
  paragraph.
- Sizes (2026-11-27): `orb_worklet.wasm` 321 KB; the page's module 3.1 MB (it embeds the
  built-in kit and three shipped songs).
- CI: the job `wasm` builds `-p orb-player -p orb-worklet` and `-p orb-web-demo` for wasm32.

## The web page (task-172)

OpenRB-338 runs in the browser as a static page: orb-ui's window on eframe's web runner, its
audio in the AudioWorklet of "The web player" above. What it does differently from the desktop
app is in `docs/ui_spec.md` section 26, how it is put together in `docs/web.md` section 7.

    scripts/build-web.sh             # writes dist/web/
    scripts/build-web.sh --serve     # then serves it at http://localhost:8338/OpenRB-338/web/
    scripts/build-web.sh --index index.json --serve   # with the collections (task-174)

- **Tools.** The pinned toolchain with its `wasm32-unknown-unknown` target
  (`rust-toolchain.toml`) and **wasm-bindgen-cli 0.2.129**, the one of "The web player" (`cargo
  install wasm-bindgen-cli --version 0.2.129 --locked`; the script checks the version) and
  **wasm-opt of binaryen version_133** (task-323), which `scripts/binaryen.sh` downloads on first
  use into `target/binaryen-version_133/` as a pinned release asset checked against its SHA-256
  (macOS and Linux, x86_64 and aarch64; the same way `scripts/wasm-check.sh` gets wasmtime; a new
  version is an edit of the version and the four checksums in that script). No trunk: the script
  runs two cargo builds, wasm-bindgen and wasm-opt.
- **Flags.** The page's module is built with `RUSTFLAGS="-C target-feature=+simd128"` (appended
  to a `RUSTFLAGS` already set; tiny-skia under resvg has SIMD paths) and only that cargo build:
  the worklet's module (the engine) and every native build are as before (the worklet's
  `orb_worklet.wasm` is byte for byte the one without the flag, so `scripts/wasm-check.sh` needs
  no new run). After wasm-bindgen, `wasm-opt -O3 -g --enable-simd` rewrites `orb_web_bg.wasm` in
  place: `-g` keeps the name section (panic stacks name the functions that survive inlining).
  The Pages workflow runs `scripts/binaryen.sh` in a step of its own, then `build-web.sh`.
- **What it writes.** `dist/web/` (ignored by git, as all of `dist/`): `index.html` (from
  `crates/orb-web/index.html`), `img/` (the landing page's `favicon.svg`, `favicon-32.png` and `apple-touch-icon.png`), `orb_worklet.wasm` (the
  worklet's module) and `pkg/orb_web.js` + `pkg/orb_web_bg.wasm` (the page's module, through
  `wasm-bindgen --target web`). Every URL in the page is relative, so the folder works from any
  path: GitHub Pages serves the project site under `/OpenRB-338/`, and the deploy (task-175) puts
  the page under `/OpenRB-338/web/`. `--serve [PORT]` serves it under that same sub-path (a
  folder of links in `target/web-serve/`, `python3 -m http.server`, default port 8338).
- **The collections** (task-174). `--index FILE` copies the collection index into the site as
  `index-v2.json` (named by its format version, `docs/web.md` section 8.5), which the page fetches for File > Open from Collection... and the mod collection
  (`docs/web.md` sections 8 and 9). Make it with `orb web-index --songs RB-SONGS/songs --mods
  RB-MODS/mods --songs-commit SHA --mods-commit SHA -o index-v2.json --output-v1 index.json` (both
  commits pushed: the page downloads the files from them). `--index-v1 FILE` also publishes the
  format 1 file `--output-v1` writes as `index.json`, which the apps deployed before 2026-11-30
  still fetch; it is removed by a later task. Without `--index` the page has no collections (the Mods menu
  is empty until a folder is picked, and Open from Collection... says the index is not available).
- **The crates.** `crates/orb-web` is the page's module (a cdylib, empty off wasm32): it calls
  `orb_ui::web::start`. orb-ui builds for wasm32 with its feature `app` (eframe with its default
  features: wgpu with WebGPU, falling back to WebGL2); on wasm32 it takes orb-player with the
  feature `web`, `wasm-bindgen`, `wasm-bindgen-futures`, `js-sys`, `web-sys` (pinned as
  orb-player's) and `web-time` 1.1.0 (std's `Instant` panics on wasm32-unknown-unknown), and it
  does not take rfd or arboard. orb-cli's library builds for wasm32 without its default
  features `cli` (clap, claxon, ctrlc: the `orb` binary needs them, `required-features`) and
  `ogg` (vorbis_rs, libvorbis in C, which does not build for wasm32-unknown-unknown); orb-ui
  takes it with `ogg` natively and without on wasm32, so the native app keeps Ogg export.
- **Version.** The About box shows the version and commit of orb-ui's build script, as
  natively (`SOURCE_DATE_EPOCH` and `ORB_BUILD_BRANCH` apply the same way).
- **Sizes (2026-11-27).** `orb_web_bg.wasm` 19.0 MB (9.2 MB gzipped; the embedded panel art,
  the built-in kit and the fonts; its name section, 2.4 MB, is kept so the console's panic stacks
  name the functions), `orb_web.js` 167 KB, `orb_worklet.wasm` 320 KB. The release build of the
  page's module takes about 1.5 minutes here.
- **Checks.** `cargo clippy --target wasm32-unknown-unknown -p orb-web --all-targets -- -D
  warnings` lints the code under `cfg(target_arch = "wasm32")` that the native clippy does not
  see; the CI job `wasm` runs it and builds `-p orb-web`.

## GitHub Actions (`.github/workflows/`)

Decisions of the user (2026-10-28): the cost of six release package jobs and the three-OS CI
on the private repository is accepted; accepting Microsoft's SDK and CRT license through
`XWIN_ACCEPT_LICENSE=1` for the local cargo-xwin builds is approved; no signing; the project is
GPL-3.0-only.

Actions are pinned to a commit SHA (the version in a comment). No workflow uses a secret.

- `ci.yml`, on every push to main and every pull request, except those that change only files
  no build or test reads (task-152; the user's list, 2026-10-30). `paths-ignore` on both
  triggers: `backlog/**`, `docs/**`, `.claude/**`, `**.md` (every Markdown file, including
  `tests/refs/MANIFEST.md`), `LICENSE` and `assets/readme/**` (the README's pictures). GitHub
  skips a run only when every changed file matches, so a commit that also touches any other
  file runs CI in full; the two lists in `ci.yml` are kept equal (YAML anchors are not used).
  Not ignored, because a test or script reads them: `scripts/` (`crates/orb-ui/src/version.rs`
  runs `scripts/version.sh`), `tools/` (tests run `tools/*.py`), `tests/`, `crates/`,
  `assets/ui/`, `assets/Standard.rbm`, `assets/app_icon.ico`, `Cargo.*`, the toolchain,
  rustfmt and clippy files, and `.github/workflows/`. Checked with `git grep` in `crates/`,
  `tools/`, `tests/` and `scripts/`: the only `docs/` and `.md` mentions are in comments and
  messages; no `include_str!`/`include_bytes!`, `build.rs` or test reads them, and no test checks
  that `tests/refs/MANIFEST.md` is up to date. `release.yml` has no filter.
  The jobs:
  - `fmt`: `cargo +nightly-2026-10-18 fmt --all --check`. `rustfmt.toml` has unstable options,
    so formatting needs a nightly; this one is pinned and installed with
    `rustup toolchain install nightly-2026-10-18 --profile minimal --component rustfmt`.
    Build, clippy and tests use the stable toolchain pinned in `rust-toolchain.toml`.
  - `test` on `ubuntu-latest`, `windows-latest` and `macos-latest`:
    `cargo clippy --workspace --all-targets --locked -- -D warnings` and
    `cargo test --workspace --locked --no-fail-fast` (one run shows every failure). Some tests
    run `tools/*.py` with Python 3 (every runner has it): `ORB_PYTHON` if set, else the first of
    `python3`, `python`, `py -3` on PATH that is Python 3 (`tests/common/python.rs`); none found
    fails the test with a message naming `ORB_PYTHON`. The tests that need `ORB_CD_ISO`,
    `ORB_THIRDPARTY_MODS_DIR`, `ORB_THIRDPARTY_SONGS_DIR` or `ORB_REAPER` (the only external
    inputs of the tests; AGENTS.md) skip when those are absent (checked locally with all of them unset). The
    synthetic recrypt tests (`crates/rbm/tests/recrypt_python.rs`, which run `tools/rbm.py`)
    need none of them.
    Linux installs `libasound2-dev` first (the workspace builds `orb-play`, `orb-ui` and the plugin, which link cpal). The Windows x86_64 job installs LLVM first
    (`scripts/install-llvm-windows.sh`, bindgen for the ASIO build, "ASIO on Windows x86_64").
  - `orb without audio libraries` (task-296) on `ubuntu-latest`, with no `libasound2-dev`:
    checks that `cargo tree -p orb-cli -i cpal` finds nothing, then builds and tests `-p orb-cli`
    alone and runs `orb render` on a committed song. This is what keeps `orb` free of the
    audio libraries (the `orb play` tests there use a stub `orb-play`; the real one is built and
    tested by the `test` jobs).
  - `plugin validators` (task-204) on `ubuntu-22.04` and `macos-latest`: bundles the plugin and
    runs `scripts/validate-plugin.sh` (pluginval) and `scripts/test-pkg-scripts.sh` (the macOS
    plugin installer's preinstall script; see "The plugin").
  - `wasm32 build and wasm-vs-native renders` (task-169) on `ubuntu-latest`: `cargo build
    --locked --target wasm32-unknown-unknown -p orb-engine -p rbs -p rbm`, the web player's
    crates (task-171: `-p orb-player -p orb-worklet`, then `-p orb-web-demo`), the web page (task-172: `-p orb-web`, and its wasm32 clippy), then
    `scripts/wasm-check.sh` on the sets that need no external input (see "The wasm build").
- `release.yml`, on a tag `v*` and by hand:
  - `prepare` computes one `SOURCE_DATE_EPOCH` and one `ORB_BUILD_BRANCH` (`scripts/release-env.sh`)
    so all packages agree. On a tag the build time is the tag's and a tag that is not
    `v<YYYY.MMDD.HHMM>` fails here, which skips every other job.
  - `package`, one job per target, each on a native runner: `ubuntu-22.04` (x86_64) and
    `ubuntu-22.04-arm` (aarch64) for Linux (the oldest LTS image: glibc 2.35); `windows-latest`
    and `windows-11-arm`; `macos-15-intel` (amd64) and `macos-15` (arm64). Each runs
    `scripts/package.sh <target>` and uploads the package (`package-<target>`) and the binaries
    (`bin-<target>`, one day) as workflow artifacts, and the plugin bundles
    (`plugins-<target>`, one day; the package holds them too, task-204).
  - The runner images change: GitHub retires old ones (macos-13 is gone, which is why amd64
    macOS uses `macos-15-intel`). Fix a label here when a run reports one as missing.
  - The Windows arm64 job installs rustup if the image has none. The Windows x86_64 job
    installs LLVM (`scripts/install-llvm-windows.sh`) before the build: the package has ASIO.
  - `dmg` (task-110, task-136), one job per macOS target after the package jobs, on the runner
    of its target (`macos-15-intel`, `macos-15`; not one runner for both, so each job needs only
    its own `bin-<target>` and the target's own tools check the image): downloads that
    `bin-<target>` and `plugins-<target>` artifacts (the bundles go into the plugin pkg,
    task-204, task-238), runs `SKIP_BUILD=1 scripts/package-dmg.sh <target>` and uploads the
    artifact `dmg-<target>` (`OpenRB-338-<YYYY.MMDD.HHMM>-<target>.dmg`), then runs
    `scripts/package-pkg.sh <target>` and uploads `pkg-<target>`
    (`OpenRB-338-Plugins-<YYYY.MMDD.HHMM>-<target>.pkg`, task-238). It reuses the package
    build and the `prepare` build time, so the app's version string is theirs.
  - `installer` (task-111), one job per Windows architecture on `ubuntu-latest` after the package
    jobs: installs NSIS (`apt-get install nsis`), downloads `bin-x86_64-pc-windows-msvc` or
    `bin-aarch64-pc-windows-msvc` and the matching `plugins-<target>` (the optional plugin
    components, task-237), runs `SKIP_BUILD=1 scripts/package-installer.sh <target>` and
    uploads the artifact `installer-x64` or `installer-arm64`
    (`OpenRB-338-<YYYY.MMDD.HHMM>-<x64|arm64>-setup.exe`). It needs no Windows runner and no
    Rust, and takes the `prepare` build time, so the installer's version is the exe's. Not run
    yet: only `actionlint` and a local run of the same script checked it (see "The CI job and
    old NSIS" below; the first release run is the check, task for it is separate).
  - `appimage` (task-112), one job per Linux architecture after the package jobs, on
    `ubuntu-22.04` (x86_64) and `ubuntu-22.04-arm` (aarch64): downloads `bin-<target>`, runs
    `SKIP_BUILD=1 scripts/package-appimage.sh <target>`, then `scripts/appimage-smoke.sh` on the
    result (a stock `ubuntu:22.04` container), and uploads the artifact `appimage-x86_64` or
    `appimage-aarch64` (`OpenRB-338-<YYYY.MMDD.HHMM>-<x86_64|aarch64>.AppImage`). It takes the
    `prepare` build time. Not run yet (the first release run is the check, task-134).
  - `release` (task-113), "draft release", only on a tag, after all the jobs above: see "Cutting a
    release" below. It is the one job with `contents: write`; the workflow's own permission is
    `contents: read`.

Validation before merge: `actionlint .github/workflows/*.yml` and `shellcheck scripts/*.sh`
(both from Homebrew). `act` was not used: it cannot run the macOS and Windows runners.

### Cutting a release (task-113)

With Claude Code, `/release` (`.claude/skills/release/SKILL.md`) runs the steps below up to the
draft: it asks before deleting old drafts, pushes the tag, waits for the draft and rewrites its
notes into New Features, Bugfixes and Other Changes. The user tests and publishes the draft.

The tag names the release moment and the user chooses it: `v` + the version of the packages,
`v<YYYY.MMDD.HHMM>`, the UTC date and time to the minute (`v2026.1028.1930` is 2026-10-28
19:30 UTC; "The version is the build time"). The packages' own build time is the tag's
(`SOURCE_DATE_EPOCH` from `scripts/version.sh --epoch TAG`, seconds 0), so every binary and file
name of the release carries the tag's version. Tag the commit to release, from the time of the
tag (UTC), on or off main:

```
git tag "v$(date -u +%Y.%m%d.%H%M)"        # e.g. v2026.1028.1930
git push origin v2026.1028.1930
```

- Preview the changelog first: `scripts/changelog.sh v2026.1028.1930` (the tag, or `HEAD` before
  tagging).
- The push starts `release.yml`. `prepare` checks the tag against
  `^v[0-9]{4}\.[0-9]{4}\.[0-9]{4}$` (and that the date exists); another tag (`v1`, `vfoo`) fails
  there with a message, the other jobs are skipped and no release is created.
- When `package`, `dmg`, `installer` and `appimage` all pass, the `release` job:
  1. downloads `package-*`, `dmg-*`, `pkg-*`, `installer-*` and `appimage-*`;
  2. `scripts/release-assets.sh` checks that exactly the 14 files of a release are there (four
     `.tar.gz`, two `.zip`, the two `.dmg`, the two plugin `.pkg`, the two `-setup.exe`, the two
     `.AppImage`, all named with the tag's version) and writes `SHA256SUMS.txt` over them (`sha256sum -c` form, sorted);
     a missing or foreign file fails the job, so a release never ships without a package;
  3. `scripts/changelog.sh` writes the release body;
  4. creates a draft release with `gh release create --draft --verify-tag`, titled
     `OpenRB-338 <version>`, with the 14 files and `SHA256SUMS.txt` attached (15 assets).
- It never publishes. The release is a draft that only the user can see: read the body and the
  assets on the Releases page, then press "Publish release" (or `gh release edit TAG --draft=false`).
  Nothing is signed (Gatekeeper and SmartScreen: "What the system shows for an unsigned
  download").
- Running the workflow again for the same tag (Re-run jobs, or "Run workflow" on the tag) deletes
  the draft of that tag and creates it anew: new body, new assets, still one release. A release
  already published is never touched: the job fails with a message.
- Where the tagged commit is on `origin/main`, the binaries show the hash without `dev-`
  (`ORB_BUILD_BRANCH=main`, `scripts/release-env.sh`); a tag on another branch shows `dev-`.
- `workflow_dispatch` ("Run workflow" on a branch) builds all the artifacts (on the run's page) with the build time now, and creates no release:
  the `release` job runs only when the ref is a tag. Run on a tag it does what the tag push does.
- **A pull request's packages.** Add the label `build-release` to the PR (the Labels menu of the
  PR page): the workflow builds all the artifacts from the PR's head commit
  (`refs/pull/N/head`, a fork's too), shown in the PR's Checks with the artifacts on the run's
  page, and creates no release. "Re-run jobs" there, or removing and adding the label, runs it
  again; any other label skips every job. A labeled run takes `release.yml` from the PR merged
  with main, so a PR whose branch predates the label trigger (or that edits `release.yml`) runs
  that version. GitHub runs no pull_request workflow on a PR with a merge conflict. For those
  (or any PR) use "Run workflow" on main with the `pr` input set to the PR's number: main's
  `release.yml` builds the PR's head, and no release is created even when started on a tag.
  A PR run has the read-only token and no secret; for a first-time contributor GitHub asks to
  approve the run ("Approve and run"), so read the PR's changes first: the run builds and runs
  them. The binaries show `dev-` (the PR head is not on `origin/main`).

`scripts/changelog.sh [--since REV] [PREV] NEW` writes the body: the commits of `PREV..NEW`,
without merge commits and without `backlog:` ones, grouped under `engine`, `player`, `cli`, `ui`,
`tools`, `tests`, `docs` (then `other` for a subject with no such prefix), each as the subject
without its prefix and the task ids of its `Task:` lines in parentheses. A subject with several
areas (`player,cli,ui: ...`) is listed once, under its first known area, with the others noted
(`(task-176; also cli, ui)`). Without `PREV` it is the greatest tag of the release form in NEW's
history other than NEW itself, so `HEAD` previews the next release (text order is version order;
`vfoo` and `v2026.1028.1500x` are ignored). The first release has no earlier tag: the whole history is listed, and the first line
says so; `--since REV` lists the commits after REV instead. Example (a scratch clone with fake
tags):

```
Changes since v2026.1028.1500 up to v2026.1029.0900: 15 commits, 9 listed (backlog commits are left out).

### tools

- Linux AppImage of OpenRB-338 (x86_64, aarch64), release.yml job (task-112)
- Windows NSIS installers, GUI-subsystem UI exe with icon (task-111)
```

Not run on GitHub yet: the `release` job needs a pushed tag; the checks are task-134.

## The macOS app and .dmg (task-110)

Double-clicking a bare binary in Finder opens Terminal, and the Dock and Activity Monitor show
the generic executable icon for it (the icon comes from the bundle's `CFBundleIconFile`; eframe
only sets the Dock icon at run time). The `.app` bundle fixes both.

`scripts/package-dmg.sh TARGET` (Mac only; `aarch64-apple-darwin` for Apple silicon,
`x86_64-apple-darwin` for Intel) builds
`dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-<target>.dmg`: one image per architecture, each about
half the size of the universal image of task-110 (the user's decision, 2026-10-29, task-136). The
script checks with `lipo -archs` that both binaries have exactly the target's architecture.
Sizes on this Mac (2026-10-29, `--profile dist`): aarch64 13,636,328 bytes, x86_64 14,610,880
(the universal one was 26,980,214). An Intel Mac needs the x86_64 image; an Apple silicon
Mac can run it under Rosetta but should take the aarch64 one.

- `OpenRB-338.app`, made by `scripts/macos-app.sh`: `Contents/MacOS/OpenRB-338` is the UI of the
  image's target only (`lipo -archs` says `arm64` or `x86_64`),
  `Contents/Resources/OpenRB-338.icns` is the `app_icon` part rendered at 16 to 1024 px
  (`cargo run -p orb-ui-art --bin ui-art -- iconset DIR`, DIR required, with the same resvg as
  the panel, then `iconutil`), and `Contents/Info.plist` has `CFBundleName` and
  `CFBundleDisplayName` OpenRB-338, the identifier `net.emphased.openrb338` (the user's choice,
  2026-10-28), `CFBundleShortVersionString` and `CFBundleVersion` = the build time as
  `YYYY.MMDD.HHMM` (see "The version is the build time"), `OpenRBBuildTime`,
  `LSMinimumSystemVersion` = the highest `minos` of the binary (`scripts/build.sh` sets
  `MACOSX_DEPLOYMENT_TARGET=11.0` for both macOS targets, so both need macOS 11.0;
  `macos-app.sh` fails if it finds no `minos`), `NSHighResolutionCapable` and
  `LSApplicationCategoryType` `public.app-category.music`.
- The CLI `orb` is inside the bundle, `Contents/MacOS/orb`, of the same architecture. Why inside and not next to the app: dragging the app to Applications installs both
  and nothing is left behind, the bundle's seal covers both, and an update replaces both.
  The cost is a longer path; `README.txt` in the image gives
  `sudo ln -s /Applications/OpenRB-338.app/Contents/MacOS/orb /usr/local/bin/orb`.
- An `Applications` link, `LICENSE` and `README.txt` (install, Gatekeeper, a note that the
  plugins come as the separate `OpenRB-338-Plugins-<version>-<target>.pkg` of the same release,
  the `orb` link). The plugins are not in the image (task-238; "The macOS pkg" in the plugin
  section). There is no background picture or icon layout (that needs Finder scripting, which
  is not reproducible on a runner).
- Signing is ad hoc only (Apple silicon refuses an unsigned bundle; no Developer ID, no
  notarization): `orb` is signed explicitly (`codesign --force -s -`; before, only the linker had
  signed it on its own), then the bundle without `--deep`, whose seal covers both executables,
  then `codesign --verify --deep --strict`.
- Reproducibility: `cp -p` and `touch -t` from `SOURCE_DATE_EPOCH` fix the times of the bundle
  and the image's files. Two runs of `SKIP_BUILD=1 scripts/package-dmg.sh` give images whose
  mounted files are byte-identical (the same sha256 for every file), but the `.dmg` files
  themselves differ (`cmp`: the header; hdiutil writes a new volume UUID and creation date),
  and hdiutil has no option for a fixed one, so the image is not byte-reproducible.

`scripts/macos-dev-app.sh` is for everyday runs: after `cargo build --release -p orb-ui` it copies
`target/release/OpenRB-338` into `target/OpenRB-338.app` (same Info.plist, icon, ad-hoc
signature); `open target/OpenRB-338.app`. Run it again after each build.

How a bundled app differs, from `lsappinfo list` for the launched copy and for the bare binary:
the bare binary has `bundleID=[ NULL ]`, `bundle path` = the binary itself and no version, so
Activity Monitor has no icon file to show; the app has `bundleID="net.emphased.openrb338"`,
its `.app` as `bundle path` and its `Version` (the build time), which is where Activity Monitor and the Dock
read the name and the icon.

In CI the `dmg` job of `release.yml` runs `SKIP_BUILD=1 scripts/package-dmg.sh <target>` over the
`bin-<target>` artifact of each macOS target, so the app carries the same version string as the `.tar.gz`
packages.

## The Windows installer (task-111)

`scripts/package-installer.sh x86_64-pc-windows-msvc|aarch64-pc-windows-msvc` builds
`dist/<target>/OpenRB-338-<YYYY.MMDD.HHMM>-x64-setup.exe` or `...-arm64-setup.exe` (names as the
user decided, 2026-10-28; task-133 for the version) with NSIS: `scripts/installer/openrb.nsi`.
NSIS rather than Inno Setup because `makensis` runs on macOS, Linux and Windows, so the same
script builds on this Mac and on a CI runner (Inno Setup needs Windows or Wine). The installer
itself is a 32-bit x86 program (the NSIS stub), which Windows on Arm runs under emulation; what
it installs is the native x64 or arm64 build.

**All users only (task-237; the user's decision, 2026-11-17).** The installer is per machine and
asks for administrator rights: the manifest says `requireAdministrator` (`RequestExecutionLevel
admin`), so there is one UAC prompt when the installer or the uninstaller starts ("Unknown
publisher", the installer is unsigned); a standard account cannot install without an
administrator's credentials. Why: the plugins belong in the machine-wide plugin folders, which
need them, and every host scans those; one layout, no per-user or per-machine choice. Before task-237 the installer was
per user (no UAC prompt, `%LOCALAPPDATA%\Programs\OpenRB-338`, HKCU).

| | Where |
|---|---|
| Program | `$PROGRAMFILES64\OpenRB-338` (`C:\Program Files\OpenRB-338`, also on arm64); `/D=DIR` changes it |
| Registry (64-bit view) | `HKLM\Software\OpenRB-338`, `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenRB-338` |
| Shortcuts | the common Start menu and desktop (`SetShellVarContext all`) |
| PATH | the machine's: `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment\Path` |
| VST3 | `$COMMONFILES64\VST3\OpenRB-338.vst3` (`C:\Program Files\Common Files\VST3`) |

**What it installs.** `OpenRB-338.exe`, `orb.exe`, `LICENSE.txt` (the GPLv3, also the installer's
license page) and `README.txt`, `Uninstall.exe`, and what the components below add. The pages:
welcome, license, components, folder, install, finish (start the app, show the readme). The
record in `HKLM\Software\OpenRB-338`: `InstallDir`, `Version` and `Vst3Dir` (the last
only when the component was installed; the earlier releases also wrote `ClapDir`, which the
installer deletes); the uninstaller removes what it names.

| Component | Default | Does |
|---|---|---|
| OpenRB-338 and orb | required | the files above; deletes the `OpenRB-338.clap` of an earlier release (task-278, below); the uninstaller; the entry in Settings > Apps > Installed apps (Add or remove programs) under `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenRB-338`: `DisplayName`, `DisplayVersion` = `YYYY.MMDD.HHMM`, `Publisher`, `DisplayIcon`, `InstallLocation`, `UninstallString`, `QuietUninstallString`, `EstimatedSize`, no Modify or Repair |
| Start menu shortcut | on | `OpenRB-338` in the common Start menu |
| Desktop shortcut | off | `OpenRB-338` on the common desktop |
| VST3 plugin | on | the bundle folder `OpenRB-338.vst3` into the VST3 folder above |
| Add orb to the PATH | off | appends the folder to the machine's PATH (`path.ps1 ... machine`) |

**An earlier per-user install (the choice of task-237).** The installer reads the `HKCU` record of
the user who runs it; if there is one it says so in a message (the log only under `/S`) naming the
folder, and that the old copy stays, with its PATH entry and shortcuts, until it is removed in
Settings > Apps (its entry; the two have the same name, the old one shows the per-user folder).
It does not migrate, run the old uninstaller or delete anything: the elevated process may run
as another account, whose `HKCU` is not the user's (then there is no note), and the old files are
not ours to remove unasked. The cost: until the old copy is removed, its per-user PATH entry and
shortcut remain beside the new ones.

**The plugin (task-237).** The folder is written to HKLM (`Vst3Dir`); a
reinstall or an upgrade deletes the old `OpenRB-338.vst3` (and an earlier copy in another folder)
and copies the new one, so no file of an old version stays; if a host holds the VST3 plugin open
the copy stops with a message (close the host).
The uninstaller deletes `OpenRB-338.vst3` (recursively, our own folder) in the recorded folder
and nothing else; `VST3` itself stays, other vendors' plugins live there. Unticking the plugin on
a later install leaves the earlier copy (and the uninstaller still removes it).

**The old CLAP (task-278).** CLAP was dropped; the releases up to v2026.1118.0919 had a "CLAP
plugin" component that put `OpenRB-338.clap` into `$COMMONFILES64\CLAP` (recorded as `ClapDir`).
The required component of the new installer calls `RemoveOldClap` (`openrb.nsi`): it deletes
that one file in `$COMMONFILES64\CLAP` and in the recorded `ClapDir` and the `ClapDir` value,
whatever components are picked, and the uninstaller does the same (`un.RemoveOldClap`); nothing
else in a CLAP folder is touched, and a file a host holds open is reported in the log. The
options `/CLAP=` and `/CLAPDIR=` are ignored. Checked by building the installer with
`makensis -WX` (the `installer` job of `release.yml` does it on every release); the install
itself is not run here. The installer job
gets the bundles from the `plugins-<target>` artifact (the package job uploads it for `dmg` too)
into `dist/<target>/plugins`, which `package-installer.sh` stages; the listing (`7zz l`) shows
`$_0_/OpenRB-338.vst3/Contents/<x86_64|arm64>-win/...` (NSIS names the output folders by the
variable that holds them).

Silent install (from an elevated prompt; the installer needs administrator rights):
`setup.exe /S [/STARTMENU=0|1] [/DESKTOP=0|1] [/PATH=0|1] [/VST3=0|1]
[/VST3DIR=DIR] [/D=DIR]` (`/D=` must be the last argument and unquoted, an NSIS
rule; `/VST3DIR=` takes quotes). Silent uninstall: `Uninstall.exe /S`, which
returns at once (it copies itself to a temporary folder to delete its own file); add `_?=DIR`
(`Uninstall.exe /S _?=C:\dir`) to wait for it, which then leaves `Uninstall.exe` behind to
delete by hand.

**The PATH.** `scripts/installer/path.ps1 add|remove DIR [user|machine]` does it (the installer
runs it with `powershell -NoProfile -ExecutionPolicy Bypass -File` and scope `machine`, the
machine's PATH in the 64-bit registry view; scope `user`, the default, edits `HKCU\Environment`
and is what the per-user installs before task-237 used): NSIS strings are 1024 characters here
(`makensis -HDRINFO`: `NSIS_MAX_STRLEN=1024`), so a long PATH would be cut, and .NET's
`SetEnvironmentVariable` turns the `REG_EXPAND_SZ` value into `REG_SZ`, so `%USERPROFILE%` in it
would stop expanding. The script reads the value unexpanded and writes `REG_EXPAND_SZ` back,
keeps every entry that is not ours exactly as it is (empty ones too), adds the folder once
(after a `;` unless the value is empty or ends with one), and the uninstaller removes our entry
and the `;` after it (a last entry: only the entry), so install then uninstall gives the value
back, except that a value without a `;` at its end ends up with one; then the installer
broadcasts `WM_SETTINGCHANGE`, so new
terminals see it (an open one does not). If PowerShell fails (a group policy that forbids
scripts even with `Bypass`), the installer says so and goes on. The uninstaller runs `remove`
whenever `path.ps1` is in the folder.

**The uninstaller** removes the files, the shortcuts, the PATH entry, the two plugin bundles
(above) and both registry keys, and
the folder if it is empty. It keeps the user's own files in the folder, and the settings file
(`%APPDATA%\OpenRB-338\OpenRB-338.toml`, and the older `ui.toml`) and songs. The installer installs no `OpenRB-338.portable` in its folder, so an installed app and plugin are not portable.

**Running programs, upgrades.** Before it changes anything, the installer and the uninstaller try
to open `OpenRB-338.exe` and `orb.exe` of the folder for writing, which fails while one runs from
it. Then a box asks to close the program (Retry or Cancel); under `/S`, or on Cancel, nothing is
changed and the exit code is 5 (tested on the test machine for both). If a file still cannot be
deleted after that (it appeared meanwhile), the uninstaller keeps the entry in Apps and the
registry keys, says so, and exits 6 (not exercised), so the uninstall can be repeated.
Installing over an
earlier version into the same folder just overwrites the files and the registry values (the
folder is remembered in `HKLM\Software\OpenRB-338` and is the default). Installing
into another folder removes the PATH entry of the earlier folder (a new one is added only if the
PATH component is ticked), moves the Apps entry to the new folder and leaves the earlier folder's
files, which can be deleted by hand. The shortcuts are overwritten.

**Checked (task-237).** Built here (macOS, NSIS 3.13, `-WX`, both architectures, `7zz l`, the
manifest checked for `requireAdministrator`), and built by `release.yml` (run 44130121208, from
commit d4cc0ef, whose installer code is the one here) for both architectures from the
`plugins-<target>` artifacts. The user ran that installer on Windows on 2026-11-17 and it passed
(install, the plugins in a host, uninstall). Not exercised: a plugin held open by a host at
uninstall, the arm64 installer on Windows on Arm.

**The GUI subsystem.** `crates/orb-ui/src/main.rs` has
`#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`: the release
and dist builds of `OpenRB-338.exe` open no console window; a debug build keeps one. `orb.exe`
(crate `orb-cli`) is unchanged, a console program. What a GUI-subsystem program loses:
`eprintln!` has nowhere to go. `attach_parent_console` (same file) attaches to the console of the
program that started it (`cmd`, PowerShell) with `AttachConsole` and points stdout and stderr at
`CONOUT$`, unless they were redirected (then they stay), so the usage text, a song that does not
open and the audio error show in a terminal. Still lost: `cmd` and PowerShell do not wait for a
GUI program, so the prompt comes back at once and the text appears over it (`start /wait
OpenRB-338.exe`, or `| more`, waits); started from the Start menu or Explorer, the text goes
nowhere (the errors that matter also show in the app's message box). `--screenshot OUT.png`
writes a file and is not affected.

**The icon and the version resource** (Windows targets only). `assets/app_icon.ico` is the
`app_icon` part of `assets/ui` rendered by `cargo run --release -p orb-ui-art --bin ui-art -- ico`
(same resvg as the panel and the macOS iconset): 16, 24, 32, 48, 64, 96, 128 and 256 pixels, PNG
entries. `crates/orb-ui/build.rs` writes an `.rc` with that icon and a `VERSIONINFO` (file and
product version `YYYY.MMDD.HHMM` as the four 16-bit numbers 2026, 1028, 1930, 0 and as text;
product name OpenRB-338, license GPL-3.0-only) and `embed-resource` compiles it (`llvm-rc` from
Homebrew LLVM on this Mac, `rc.exe` on a Windows runner) into the binary of `orb-ui` only, only
when the target is Windows. A failure fails the build. The test
`ico_has_the_sizes_and_the_committed_file_matches` (`crates/orb-ui-art/tests/art.rs`) checks the
committed file's sizes; the pixels are not compared byte for byte (two CPUs can round the last
bit differently), so regenerate the file when `app_icon.svg` changes.

`setup.exe` and `Uninstall.exe` have the same icon (`MUI_ICON`, from `assets/app_icon.ico`).

**The CI job and old NSIS.** `windows-latest` has no NSIS (the runner-images list has Inno Setup
and WiX, not NSIS), so the job runs on Ubuntu, whose apt NSIS is older than the 3.13 checked
here (3.08 on ubuntu-24.04, as reviewed). The script uses nothing that is new in 3.13 as far
as I can tell from reading it (`Unicode true`, MUI2, FileFunc, LogicLib `${ForEach}`,
`nsExec`, `SendMessage /TIMEOUT`, `ManifestDPIAware` all exist in 3.0x), and the job sets
`MAKENSIS_FLAGS` empty (no `-WX`), so a warning of the older makensis cannot stop a release. It
was not run on 3.08: the first release run is the check.

**Reproducible.** NSIS 3.13 honors `SOURCE_DATE_EPOCH` (`makensis -HDRINFO` lists
`NSIS_SOURCE_DATE_EPOCH`; the header time), and the script
copies the files into a stage folder with the build time as their mtime (NSIS stores it), so two
runs over the same binaries give byte-identical installers (checked here, both architectures).

**The installer is a PE of its own:** `file` says `PE32 executable (GUI) Intel 80386, Nullsoft
Installer self-extracting archive`, `7zz l` lists its files.

### Checked (2026-10-28, this Mac and the Windows test machine)

The command line tool was still called `rb` (`rb.exe`) in these runs; task-068 renamed it `orb`.

With `SOURCE_DATE_EPOCH=1793215800` (version `2026.1028.1930`):

| File | Bytes |
|---|---|
| `OpenRB-338-2026.1028.1930-x64-setup.exe` | 8,395,465 |
| `OpenRB-338-2026.1028.1930-arm64-setup.exe` | 7,498,263 |

- Local: `makensis -V2 -WX` (warnings are errors) builds both; `7zz l` lists `OpenRB-338.exe`,
  `rb.exe`, `LICENSE.txt`, `README.txt`, `path.ps1` and the uninstaller; `llvm-readobj
  --file-headers` says `IMAGE_SUBSYSTEM_WINDOWS_GUI` for `OpenRB-338.exe` and
  `IMAGE_SUBSYSTEM_WINDOWS_CUI` for `rb.exe` (`file`: `PE32+ executable (GUI)` and
  `(console)`), machine AMD64 and ARM64; `llvm-readobj --coff-resources` lists 8 `RT_ICON`, the
  `GROUP_ICON` and the `VERSIONINFO` (file version 2026.1028.1930.0).
- On the Windows test machine (Windows 11 build 26200, x64; folder `C:\re\rb\inst111`, never
  the ReBirth installation, deleted afterwards): `setup.exe /S /PATH=1 /DESKTOP=1
  /D=C:\re\rb\inst111\app` exits 0, the six files are there, the `Uninstall` registry key has the
  name and version `2026.1028.1930`, both shortcuts exist, PATH is still `REG_EXPAND_SZ`
  with the folder appended and the old entries intact; the file properties show the version and
  product name; `rb.exe --help` prints; `OpenRB-338.exe` starts (window title `OpenRB-338 -
  Untitled`, the panel in a screenshot) with no child process (no console host);
  `OpenRB-338.exe --bogus` with stderr redirected to a file writes the usage text and exits 2,
  and started through ShellExecute from PowerShell it exits 2. `Uninstall.exe /S _?=...` exits
  0 and removes the registry keys, both shortcuts and the PATH entry (PATH equal to before),
  leaving only `Uninstall.exe`. The first uninstall, by the first draft of `path.ps1`, also
  dropped an empty entry at the end of PATH; the script was changed to keep other entries
  exactly and the cycle repeated. The whole cycle was run again with the final x64 installer
  (sha256 `374d8097...5267`) after the review round: install, `rb --help`, app start, then
  `setup.exe /S` over the running app (exit 5, nothing changed), `Uninstall.exe /S` of the
  running app (exit 5, files and the Apps entry kept), an install in place over the closed app
  (exit 0), an install into a second folder (the PATH entry of the first folder is gone, the
  Apps entry points to the second), and uninstalls; the PATH value was byte-identical to its
  start. The exit-6 path (a file that cannot be deleted) was not exercised.
- `assets/app_icon.ico` and a fresh `ui-art ico` on this host (aarch64 macOS) are byte-identical
  (`cmp`, sha256 `67f66747...c366e7`); other CPUs may differ in the last bit of a pixel, which is
  why the test compares sizes only.
- The icon path in `build.rs` is not canonicalized (a native Windows `\\?\` path may not open in
  `rc.exe`). The native-Windows build (`windows-latest`, `windows-11-arm`: `ci.yml`, the release
  package jobs, with `rc.exe`) was not run here and is unverified until a CI Windows job runs;
  the cross build with `llvm-rc` was.
- Not checked: the arm64 installer was not run (the machine is x64); `AttachConsole`'s visible
  output was not seen (the test machine's console cannot be read back through rcs; the code runs
  without a crash and does not change the exit code); the installer's own wizard pages were not
  clicked through (only `/S`); the `installer` jobs of `release.yml` ran nowhere (the first
  release run checks them, with Ubuntu's older makensis).

## The AppImage (task-112)

One file per architecture, `OpenRB-338-<YYYY.MMDD.HHMM>-x86_64.AppImage` and `-aarch64.AppImage`
(the version is the build time, `scripts/version.sh`), that runs on most distributions without
installing: `chmod +x` it and run it. Not signed (decided 2026-10-28). The `.tar.gz` of task-108
stays as the plain form.

**Build.** `scripts/package-appimage.sh <target>` takes `dist/<target>/bin/` (the `dist`-profile
binaries, built by `scripts/build.sh` in the Ubuntu 22.04 image or on the 22.04 runner), lays out
an AppDir and packs it with appimagetool. The tool is pinned: appimagetool 1.9.1, downloaded from
its GitHub release into `dist/tools/` and checked against the sha256 in the script
(`ed4ce84f...` for x86_64, `f0837e74...` for aarch64; both equal the digests GitHub shows for the
release assets). It runs with `--appimage-extract-and-run`, so no FUSE is needed (CI runners and
containers have none). The packing runs natively on a Linux host of the target's architecture
and in the `openrb-linux-build:<arch>` Docker image anywhere else, so on this Mac it needs a
running Docker (the script does not start it; the other architecture is emulated and slow). The
icons are rendered on the host by `ui-art iconset` (cargo; resvg), so the host needs the Rust
toolchain. The AppDir:

| Path | Contents |
|---|---|
| `AppRun` | runs `usr/bin/OpenRB-338`; runs the bundled CLI when the AppImage is started through a symlink named `orb` or with `--orb` as the first argument |
| `OpenRB-338.desktop` (and `usr/share/applications/`) | `Name=OpenRB-338`, `Exec=OpenRB-338 %f`, `Categories=AudioVideo;Audio;Music;`, `StartupWMClass=OpenRB-338` (the app id the window sets, so Wayland and X11 shells match the window to the entry) |
| `OpenRB-338.png`, `.DirIcon`, `usr/share/icons/hicolor/{16,32,64,128,256,512}.../apps/OpenRB-338.png` | `assets/ui/app_icon.svg` rendered by `ui-art iconset` |
| `usr/bin/OpenRB-338`, `usr/bin/orb`, `usr/bin/orb-play` | the three programs (RUNPATH `$ORIGIN/../lib`) |
| `usr/lib/libxkbcommon.so.0`, `libxkbcommon-x11.so.0`, `libxcb-xkb.so.1` | the bundled X11 keyboard libraries (RUNPATH `$ORIGIN`), added by `appimage-pack.sh` |
| `LICENSE`, `usr/share/doc/OpenRB-338/LICENSE` | GPL-3.0-only |

**The CLI is inside** (decision of this task, since nothing decided otherwise). A user who has
only the AppImage then also has the command line tool, and `orb` costs only a second binary of the
same code (the engine and the embedded standard kit are in both). Use it as
`OpenRB-338-<version>-x86_64.AppImage --orb render SONG.rbs -o SONG.flac`, or make a symlink
`ln -s OpenRB-338-<version>-x86_64.AppImage ~/bin/orb` and run `orb render ...`: the AppImage
runtime sets `ARGV0` to the name it was called by, and `AppRun` tests it. Measured on the
aarch64 AppImage in an `ubuntu:22.04` container, under `--appimage-extract-and-run` too: a
symlink named `orb` printed the same help as `--orb --help`. The `.tar.gz` stays for anyone who
wants a plain `orb` without the AppImage.

**What is bundled and why (task-166).** `OpenRB-338`, `orb`, `orb-play` (task-296) and three libraries in `usr/lib`:
`libxkbcommon.so.0`, `libxkbcommon-x11.so.0` and `libxcb-xkb.so.1`. Both binaries are Rust with
the C parts (the vendored libvorbis) linked in statically, and the rest of the system set below
must come from the host (a bundled `libasound`, GL or X11 would have to match the host's sound
server, driver and display stack, and bundling glibc or the GL stack is what breaks AppImages on
other distributions). The three keyboard libraries are the exception: winit loads
`libxkbcommon-x11` with `dlopen`, and when it is missing the program panics at startup
("Library libxkbcommon-x11.so could not be loaded", xkbcommon-dl). A bare X11 system lacks it:
the AppImage catalog's test runner (Ubuntu 22.04, Xvfb, icewm, no `libxkbcommon-x11-0`) failed
on exactly that (PR 11064 of AppImage/appimage.github.io). They are small, only depend on glibc
and libxcb (which every X11 system has), and have a stable ABI. Their source is the Ubuntu 22.04
build image (`libxkbcommon-x11-0` in `scripts/docker/linux-build.Dockerfile`; the 22.04 runner
installs the same package in `release.yml`), so they need no newer glibc than 2.35.
`scripts/appimage-pack.sh` copies them (looked up with `ldconfig -p`, for the target's
architecture; a missing one fails the build) before it runs appimagetool, and sets the search
path with `patchelf` (the image and the runner install it): `RUNPATH $ORIGIN/../lib` on the two
programs in the AppDir (the `.tar.gz` binaries stay unchanged) and `RUNPATH $ORIGIN` on the
three libraries, because a RUNPATH is not inherited: libxkbcommon-x11 finds libxcb-xkb and
libxkbcommon through its own. There is no `LD_LIBRARY_PATH`, which would leak into the
programs the app starts (zenity for the file and crash dialogs would load our 22.04 copies in
place of its own). The bundled copies are used also when the host has its own: one tested
version instead of the host's, and no case where a host copy is too old. The cost is that the
bundled libxkbcommon reads the host's keymap data (`/usr/share/X11/xkb`) like any copy does, so
it needs the host's `xkb-data` (every desktop has it). Wayland sessions load the bundled
libxkbcommon too. `scripts/appimage-smoke.sh` checks that
the AppDir has exactly these five ELF files and no `libc.so`, `ld-linux`, `libm`, `libpthread`
or `libdl`, and its container does not install the three libraries (it fails when one is there).

**The host provides:**
- glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 and newer; the most recent symbol the
  programs use is `GLIBC_2.35`, see "What may ship"; both architectures);
- `libasound.so.2` (`libasound2` on Debian and Ubuntu, `alsa-lib` on Fedora and Arch): without
  it OpenRB-338 and `orb-play` fail (`orb` does not need it); a PipeWire or PulseAudio system has the ALSA plugins for it;
- for the window: X11 (`libxcursor1`, `libxrandr2`, `libxi6`; the X11 libraries are loaded at
  run time; the keyboard libraries are bundled) or Wayland (`libwayland-client0`), and
  a graphics driver, Vulkan or OpenGL, either one. The window is drawn by wgpu, whose backends
  are Vulkan and OpenGL (EGL) here (Metal and DX12 are on the other systems). egui-wgpu asks
  for all of `Backends::PRIMARY | GL` with `PowerPreference::HighPerformance`, and wgpu sorts
  every adapter it finds by device type (discrete GPU, integrated GPU, other, virtual, CPU;
  wgpu-core `get_order`), the first one wins, and a tie keeps the backend order, Vulkan before
  OpenGL. So OpenGL is used when no Vulkan adapter exists, and the `WGPU_BACKEND` variable
  (`vulkan` or `gl`) forces one. Vulkan needs
  `libvulkan1` and an ICD (Mesa: `mesa-vulkan-drivers`, which has lavapipe, software
  rendering). OpenGL needs **`libegl1`** (`libEGL.so.1`, which wgpu loads at run time) and a
  Mesa or vendor EGL driver (`libegl-mesa0`, `libgl1-mesa-dri`; a desktop has them). Without
  `libEGL.so.1` and without a Vulkan ICD wgpu fails with
  "FailedToCreateSurfaceForAnyBackend" (since task-328 the app then tries OpenGL through glutin,
  GLX or EGL, and stops only when that fails too: "The window's renderer" below); that was the error of the first task-112 smoke run,
  whose OpenGL run only lacked `libegl1` (task-135: the fallback needed no wgpu setting).
  **Windows (task-177)** asks for DX12 only when `WGPU_BACKEND` is unset (`main.rs`
  `wgpu_backends`; macOS and Linux keep egui-wgpu's `PRIMARY | GL`), and there is no fallback
  probe: `WGPU_BACKEND=vulkan` or `gl` overrides it, and a machine with no DX12 adapter stops
  with a box (and a stderr line) that names `WGPU_BACKEND` (since task-328 only after OpenGL
  failed too: "The window's renderer" below). Why: with the default, wgpu loaded
  and enumerated every Vulkan driver, and Intel's (`igvk64.dll` 31.0.101.2140) crashes there
  with an access violation, so v2026.1103.0917 exited silently before the window appeared
  (GitHub issue #10; the same crash is reported for another egui/wgpu app, storytold/wordcraft
  #170). The crash itself could not be reproduced (no such driver on the test machine); the
  test machine (AMD Radeon) printed `gpu: Dx12 IntegratedGpu ...` with nothing set,
  `gpu: Vulkan ...` with `WGPU_BACKEND=vulkan` and `gpu: Gl ...` with `WGPU_BACKEND=gl`.
  `ORB_GPU_INFO=1` makes OpenRB-338 print the adapter it chose (`gpu: Vulkan Cpu
  llvmpipe ...`). The smoke test (xvfb, `ubuntu:22.04`, aarch64) takes a `--screenshot` with
  `WGPU_BACKEND=vulkan`, with `WGPU_BACKEND=gl`, with nothing forced and a Vulkan ICD present
  (it chose Vulkan: lavapipe and Mesa's OpenGL are both device type CPU, a tie, so the backend
  order decides), and with the Vulkan ICDs hidden (`VK_ICD_FILENAMES=/nonexistent`), which
  chose OpenGL; each asserts the backend. Not tried on a real desktop (task-134).

FUSE 2 (`libfuse2`) lets the AppImage mount itself. Without it, run
`./OpenRB-338-<version>-x86_64.AppImage --appimage-extract-and-run`, or `--appimage-extract` and
`squashfs-root/AppRun`.

**Checked (2026-10-29, this Mac, Docker Desktop on Apple silicon; the CLI was still called `rb`
then, task-068 renamed it `orb`).** Both AppImages were built
for real with `scripts/package-appimage.sh` (binaries from `scripts/build.sh` in the Docker
image, `SOURCE_DATE_EPOCH=1793215800`) and passed `scripts/appimage-smoke.sh`:

| AppImage | Size | sha256 |
|---|---|---|
| `OpenRB-338-2026.1028.1930-x86_64.AppImage` | 15317496 B | `088ec470...2827a1` |
| `OpenRB-338-2026.1028.1930-aarch64.AppImage` | 14547464 B | `def28e2c...178a9d` |

The smoke test found: the desktop entry valid (`desktop-file-validate`), the six icon sizes and
`LICENSE`; exactly two ELF files (`usr/bin/OpenRB-338`, `usr/bin/rb`) and no glibc file;
the highest glibc symbol `GLIBC_2.35` (OpenRB-338) and `GLIBC_2.34` (rb), both architectures
(`objdump -T`); `rb --help` and `rb info` on `tests/songs/shipped/Calm.rbs`; the symlink named
`rb`; and a PNG (191621 B on aarch64, 191815 B on x86_64) from `--demo --screenshot` under xvfb
through Vulkan (lavapipe). The aarch64 AppImage ran as an AppImage (`--appimage-extract-and-run`,
native on Apple silicon). **The x86_64 one could not be exec-ed in Docker Desktop's amd64
emulation** (`Exec format error` for the AppImage runtime and for the x86_64 appimagetool: the
ELF header has the AppImage marker in `e_ident`, ABI version 65), although the static x86_64
programs inside run. So, only when `ORB_APPIMAGE_EMULATED` is `1` (the scripts compute it from `uname`
for x86_64 on a macOS host and never inherit it; `release.yml` never sets it, and on Linux and in CI a runtime that does not run fails the
script), `scripts/appimage-pack.sh` unpacks appimagetool with `unsquashfs`, and the smoke test
unpacks the x86_64 AppImage's squashfs and runs its `AppRun` (with `ARGV0` set by hand for the
symlink test). This emulated run is local only: everything but the x86_64 runtime was
exercised, and the x86_64 runtime itself (and so `--screenshot` through it) was not. A real x86_64 Linux host or the CI runner runs it. The first release
run (task-134) still has to check the runners and a real desktop.

## The landing page (task-212)

The page at https://pingw33n.github.io/OpenRB-338/ is plain HTML and CSS with a little
JavaScript, its source in `site/` (`index.html`, `style.css`, `detect.js`, `app.js`, `img/`).
No framework, no build tool beyond `tools/build_site.py`.

- **Build** into one folder (the release tag is a parameter):
  `python3 tools/build_site.py --tag v2026.1118.0730 --out _site` (`_site/` is git-ignored).
  Open `_site/index.html`, or serve it: `python3 -m http.server -d _site`. `--release-sizes`
  reads the release's assets with `gh release view` (which needs `gh` logged in, and sees a
  draft release as its owner) and writes each file's size on its button next to the format
  (`.dmg, 13.9 MB`; decimal megabytes); it fails when the release lacks a file the page links.
  Without it a button names the format only. The two collection zips are made by GitHub on
  request without a length, so their sizes are constants of the script (`SONGS_DETAIL`,
  `MODS_DETAIL`). `--check-urls` sends an
  HTTP HEAD for every download link and fails on a link that does not answer 200 (a draft
  release's assets are not public, so it fails until the release is published). `--web DIR`
  copies the web app's build to `_site/web/` (task-175).
- **Download links** are written into the HTML at build time from the release tag, with the asset
  names that `scripts/release-assets.sh` checks (`OpenRB-338-<version>-<target>.dmg`, ...):
  `https://github.com/pingw33n/OpenRB-338/releases/download/<tag>/<name>`. They are not the
  `releases/latest/download/NAME` form (the names carry the version) and the visitor's browser
  never calls the GitHub API (no rate limit). `tools/build_site_test.py` checks the 14 names
  against `release-assets.sh`.
- **The download section** has a tab per system (macOS, Windows, Linux), the detected one
  selected, and per architecture a Standalone and a Plugins button (Windows: one installer that
  holds the plugins). `site/detect.js` (`navigator.userAgentData`'s architecture where the
  browser gives it, else the user agent) detects the system and processor. When the processor
  is unknown it shows both: Safari and Firefox on an Apple silicon Mac say "Intel", and Windows
  on ARM says "x64" in the user agent, so macOS and Windows without `userAgentData` get both
  groups; Linux's `x86_64`/`aarch64` in the user agent is trusted; a phone or an unknown system
  gets the macOS tab. Clicking a macOS button starts the download and shows the box of
  `app.js`: the binaries are not signed or notarized, with the steps for the file just
  downloaded (Open Anyway, and the `xattr` command: on the `.pkg` itself, or on the app copied
  out of the `.dmg`, since the image needs none), as README's Quick
  start. Without JavaScript the page lists every system and both architectures. Tested by
  `node site/detect_test.js` on macOS, Windows, Linux and phone user agents.
- **The look** is the panel's, made in `site/style.css` from the colors and gradients of
  `crates/orb-ui-art/src/parts.rs` and `svg.rs`: the page is a unit on the desk
  (`img/desk.webp`) between two wooden sides (`img/wood.webp`), every section a gray
  speckled plate (`img/plate.webp`) on the dark seams, every section title a glossy header bar
  with its lit lamp (`img/power_*_on.svg`; red as PATTERN, blue as the effects, olive as MIX),
  the features on the 303's silver face, the system tabs as pattern buttons, the download
  buttons as the 808's orange step keys, and the release on a red display. The other SVGs are copies of `assets/ui/`. There is one look, no
  light variant.
- **The textures** are pictures, made by `tools/site_textures.py` (Pillow and headless
  Firefox): it draws `tools/site_textures/plate.svg` and `wood.svg` (written by hand from the
  art's definitions `GRAY`, `GRAIN_GRAY` and `wood_left.svg`, every noise stitched so the tile
  repeats without a seam) and `assets/ui/desk_tile.svg` at 2 pixels per unit and writes
  `site/img/plate.webp` (71 KiB), `wood.webp` and `desk.webp`. The page does not use the SVGs
  themselves as backgrounds, and fixes no background, because Safari redraws SVG noise filters
  (feTurbulence) while scrolling: the page scrolled slowly there and its background flickered.
- **For search engines and link previews** the page has one `h1` (the wordmark, with its text
  as the image's `alt`), a title, a description of at most 160 characters, the canonical
  address, Open Graph tags with the picture `img/og.jpg` (1200 x 630, the standalone window,
  made by `tools/site_images.py`), and a schema.org `SoftwareApplication` block (JSON-LD) with
  the release's version. `build_site.py` writes them from `SITE_URL` and `DESCRIPTION` and
  adds `sitemap.xml`. There is no `robots.txt`: it only counts at the host's root
  (`pingw33n.github.io/robots.txt`), which belongs to another repository; without one,
  everything may be crawled. All text and every download link are in the HTML itself, so a
  crawler needs no JavaScript.
- **The visitor count** is GoatCounter (https://openrb338.goatcounter.com, the dashboard; the web app has its own, https://openrb338-web.goatcounter.com, below; the old https://pingw33n.goatcounter.com site holds the landing page's counts until the change of 2026-11-27): a
  script in the `<head>` of `site/index.html` (`data-goatcounter` names the count endpoint,
  `src="https://gc.zgo.at/count.js"`, async). It is cookieless, so no consent banner is needed.
  It is the page's only third-party request: the page loads nothing else from another host, and
  its links to GitHub are navigations. `tools/build_site_test.py` asserts the script in the
  built page. The web app's page (`crates/orb-web/index.html`, deployed under `web/`) carries
  the same script with `data-goatcounter="https://openrb338-web.goatcounter.com/count"`
  (dashboard https://openrb338-web.goatcounter.com): page views only, no custom events.
- **The icons** are inline SVG symbols of `site/index.html`: the download arrow and the GitHub
  mark from Octicons (MIT), and the three system marks on the tabs and in "All downloads" from
  Font Awesome Free 6.7.2 brands (CC BY 4.0, credited in a comment next to them). "All
  downloads" lists every asset of the release by system, with its format and size.
- **The font** is Inter, as the panel's labels: `tools/site_fonts.py` (fontTools) writes
  `site/fonts/Inter-Medium.woff` and `Inter-Bold.woff`, the printable ASCII subset of
  `crates/orb-ui-art/fonts/` (20 KiB each), with the license.
- **The logo** is the panel's wordmark (`logo.svg` = `assets/ui/logo.svg`) on the top plate,
  as on the transport, next to the full app icon (`icon.svg` = `assets/ui/app_icon.svg`, a
  plain copy: the 64 px canvas with the tile's 6 px margin), without the animation.
- **The favicon** fills its canvas with the tile: `favicon.svg` is the same drawing as
  `app_icon.svg` with `viewBox="6 6 52 52"` and `width`/`height` 52 (made from it, the corners
  outside the rounded tile stay transparent), and `favicon-32.png` is the tile cropped from the
  1024 px iconset PNG and resized to 32x32 (LANCZOS, RGBA) by `tools/site_images.py --iconset DIR`,
  the same crop as `apple-touch-icon.png`. The header logo uses `icon.svg`, not the favicon.
- **Screenshots and favicons:** `tools/site_images.py` (Pillow) makes `site/img/standalone*.webp`
  and `plugin*.webp` (a page copy 1200 px wide at quality 75 and the full-size copy of the zoom at quality 92; sRGB, no
  metadata) from the user's window screenshots, laying the plugin window over the REAPER window
  at the offset that matches the intended layout, and `favicon-32.png` and `apple-touch-icon.png`
  from `orb-ui-art iconset DIR` (`--iconset DIR` alone makes just the two icons); its docstring has the command. A click on a screenshot opens
  the full-size file in an overlay (Esc or a click closes it); without JavaScript the link
  opens the file.
- **The workflow** `.github/workflows/pages.yml` runs when a release is published (a tag push
  only makes a draft whose assets are not public) and by hand (`workflow_dispatch`, optional
  `tag`, else the latest published release). The `build` job runs the two tests, builds with
  `--release-sizes --check-urls` and uploads the Pages artifact; the `deploy` job alone has `pages: write` and
  `id-token: write`. Actions are pinned by SHA. The site is one artifact: the web app (task-175)
  is built in the `build` job and copied to `web/` with `--web`.
- **The web part** (task-175; no page links to `/web/` yet, task-321). Before the site is built
  the `build` job: takes `SOURCE_DATE_EPOCH` and `ORB_BUILD_BRANCH` from `scripts/release-env.sh`
  (task-333): with the argument `TAG` when HEAD is the tag's commit, so the About box shows the
  tag's version, `2026.1127.1200`, as the packages do; without one, which gives the build time
  (now, UTC), when HEAD is another commit (a run by hand on a main that moved past the
  release); the log says which and how many commits past (the checkout has the full history); installs wasm-bindgen-cli at the version
  `scripts/build-web.sh` names (`rust-cache` keeps the binary between runs); asks each
  collection's current commit with `git ls-remote`; takes each collection's part from the cache
  or, on a miss, clones it (the next bullet); builds `orb`; runs `orb web-index --songs-part
  .../songs.part --mods-part .../mods.part --songs-commit SHA --mods-commit SHA` with the
  commits that were asked, so `web/index-v2.json` pins them (and `--output-v1` writes
  `index.json`, format 1, kept for the old apps); runs `scripts/build-web.sh --index ...
  --index-v1 ...`; and passes `dist/web` to `tools/build_site.py --web`. A last
  step fails the run when the site is 400 MiB (409,600 KiB) or more (the Pages limit is 1 GB). The web app is
  built from the commit the run is on (the tag for a published release, `main` for a run by
  hand) with the tag's version only when that commit is the tag's, else the build time.
- **The collection cache** (task-322). A run clones a collection (rb-mods 1.9 GiB, about 2
  minutes; rb-songs 150 MB) only when it has no cached part for the collection's current
  commit. A part is what `orb web-index` derives from one collection alone: `--write-songs-part
  FILE` (the song rows with their size, SHA-256 and facts, without `mod_variants`) and
  `--write-mods-part FILE` (the mod rows); `--songs-part` / `--mods-part` take them in place of
  `--songs` / `--mods`. The song-to-mod resolution (`mod_variants`) is made when the parts are
  combined, so it is current when only one side came from the cache; `index-v2.json` is byte for
  byte the full run's over the same commits (`tests/web_index.rs`, `parts_combine_to_the_full_index`).
  Two `actions/cache` steps (pinned by SHA) hold the parts, each under the key
  `web-index-songs-HASH-COMMIT` / `web-index-mods-HASH-COMMIT`: COMMIT is the collection's
  `git ls-remote` head, and HASH is `hashFiles` of `crates/orb-cli/src/webindex.rs` (its
  `VERSION` is the index format version, and the part code), and in `crates/orb-cli/src` `info.rs`,
  `mods.rs`, `render.rs` (`read_song`), `fs.rs` and `lib.rs`, then `crates/orb-engine/src` (the
  song conversion `orb_engine::load`), `crates/rbs/src`, `crates/rbm/src` and `Cargo.lock`, so a change to the format or to
  what reads the files is a miss for both collections and a new commit is a miss for that
  one. On a miss `scripts/clone-collection.sh NAME COMMIT DEST` fetches that commit at depth
  1 (not the head, which a push may have moved) and the part is made from the clone; the cache
  saves it at the end of a successful job. The "Index the collections" step logs per
  collection `part from the cache, not cloned` or `cloned, part made`. GitHub deletes a cache
  entry that was not used for 7 days (and the oldest ones past 10 GB of the repository's
  caches), so after a quiet week the next run clones once again and fills the cache.
- **Redeploying after a collection changes:** Actions > pages > Run workflow on `main` (leave
  `tag` empty for the latest release); the run clones the collection whose commit changed (the
  other part comes from the cache) and writes new `index-v2.json` and `index.json`. The index is the only thing that changes with the collections, and the deployed
  page keeps downloading from the commits its index pins until then.
- **Size of the site (2026-11-27, a local run of the same steps):** 22.0 MiB (22,532 KiB) in all:
  `web/` 20 MiB (`orb_web_bg.wasm` 18.2 MiB, `index.json` 905 KiB (now `index-v2.json`, with `index.json` of format 1 beside it) for 5804 songs and 326 mods
  at rb-songs 59a40e4 and rb-mods bfbd8c9, `orb_web.js` 169 KiB, `orb_worklet.wasm` 313 KiB), the
  landing page about 2 MiB. Cloning `rb-mods` (1.9 GiB with its `.git`) took 108 s locally and
  `rb-songs` 9 s; indexing 7.9 s, the two wasm builds 1 min 52 s with a warm cache.
- **The user's one-time setting:** Settings > Pages > Build and deployment > Source: GitHub
  Actions. Until it is set, the `deploy` job fails at `deploy-pages` with an error that Pages is
  not enabled for the repository.
- **The user's second one-time setting:** Settings > Environments > github-pages > Deployment
  branches and tags: the branch `main` (for a run by hand) and the tag rule `v*` (a run on a
  published release runs on its tag). Without the tag rule the `deploy` job of a published
  release fails with "Tag ... is not allowed to deploy to github-pages due to environment
  protection rules"; deploy by hand then with Run workflow on `main` and the release's tag
  (task-318).

## The plugin (task-204)

The VST® 3 instrument (`crates/orb-plugin`, docs/plugin.md) ships as the bundle
`OpenRB-338.vst3` (CLAP was dropped, task-278; docs/plugin.md section 7.2). VST is a registered trademark of Steinberg Media Technologies GmbH.
The attribution (Steinberg's logo and the trademark line) is in Help > Plugin Usage only, the VST3
plugin's page (docs/plugin_usage.md, task-239): no README, package text or release note carries it.

**Building.** For everyday work: `cargo xtask bundle orb-plugin --release` (the alias in
`.cargo/config.toml`; add `--target T` for another target) lays them out in `target/bundled/`.
The release scripts build the library together with the apps: `scripts/build.sh TARGET` adds
`-p orb-plugin` to its `cargo build` (profile `dist`, so also with `cargo-xwin` and in Docker),
then runs `cargo xtask bundle orb-plugin --no-build --profile dist --target TARGET` and copies the
two bundles to `dist/<target>/plugins/`. `--no-build` is the xtask's own flag (it only lays out
the bundles). On macOS the bundler signs each bundle ad hoc (`codesign -f -s -`), like the app;
there is no Developer ID signing or notarization.

**Where they go.** `scripts/package.sh` puts `plugins/` (both bundles) into every package archive
(all six targets, with the plugin folders of the OS in its `README.txt`); `scripts/package-dmg.sh`
is not given them; `scripts/package-pkg.sh` packs them into
`OpenRB-338-Plugins-<version>-<target>.pkg`, a release asset of its own (task-238; below). It
checks the signature (`codesign --verify --strict`) and that the library has the target's
architecture only. In `release.yml` the package jobs upload `plugins-<target>` (one day) for the
`dmg` jobs, and for the Windows `installer` jobs, whose optional components copy the bundles to
the machine-wide plugin folders ("The Windows installer").
`scripts/build-all.sh` needs no change: it calls `package.sh`, so a skipped target skips its
plugin too. Built and checked on this Mac (aarch64-apple-darwin) only; the other five are the
same code path, run first by the release workflow.

**Installing** by hand (copy the bundle, restart or rescan the host; the Windows installer always
uses the machine-wide folders, the per-user ones below are for a manual install only):

| OS | VST3 |
|---|---|
| macOS | `~/Library/Audio/Plug-Ins/VST3/` (all users: `/Library/Audio/Plug-Ins/VST3/`) |
| Windows | `%COMMONPROGRAMFILES%\VST3\` (current user only: `%LOCALAPPDATA%\Programs\Common\VST3\`) |
| Linux | `~/.vst3/` (or `/usr/lib/vst3/`) |

**Removing the old CLAP** (task-278): the Windows installer and the macOS pkg delete the
`OpenRB-338.clap` of an earlier release; a `.dmg` or archive install cannot, so their READMEs say
to delete it by hand: `/Library/Audio/Plug-Ins/CLAP` or `~/Library/Audio/Plug-Ins/CLAP` (macOS),
`~/.clap` or `/usr/lib/clap` (Linux), `%COMMONPROGRAMFILES%\CLAP` or
`%LOCALAPPDATA%\Programs\Common\CLAP` (Windows, a manual copy).

**The macOS pkg** (task-238). The `.dmg` held links to the two system folders to drag the
bundles onto; macOS creates neither folder (only plugin installers do), so a link was broken on
a fresh Mac and a drop did not work. Now `scripts/package-pkg.sh TARGET` builds
`dist/<target>/OpenRB-338-Plugins-<YYYY.MMDD.HHMM>-<target>.pkg` (`pkgbuild` and `productbuild`,
which ship with the Xcode command line tools, so the macOS jobs need nothing more) from
`dist/<target>/plugins/`. The pkg is a release asset of its own, not part of the `.dmg` (the
user's decision, 2026-11-17: the image holds only the app, the `Applications` link, `LICENSE`
and `README.txt`, which names the pkg). The `dmg` job of `release.yml` runs the script after
`package-dmg.sh` and uploads `pkg-<target>`; `release-assets.sh` requires both pkgs. No icon
layout: none was ever made, see task-215.
- The Installer's welcome page (`productbuild --resources`, `welcome.txt`) carries what the
  `.dmg` README cannot: how to open the unsigned pkg, what is installed where, the quarantine
  note and the removal (the README repeats it in short).
- One component package, `net.emphased.openrb338.plugin.vst3`, with
  `--install-location /Library/Audio/Plug-Ins/VST3` (the Installer creates the folder), owner
  root:wheel (`--ownership recommended`), version = the build time. (Until task-278 a second
  package, `.clap`, installed the CLAP bundle.)
- A Distribution with one choice, "VST3 plugin" (`customize="never"`). Machine-wide only (`enable_localSystem`; the Installer asks
  for the admin password once). `hostArchitectures` is `arm64` in the aarch64 pkg, `x86_64,arm64`
  in the x86_64 one.
- Upgrade: the component plist is an empty array, so `pkgbuild` records no bundle (the default
  would write `<bundle>`, `<upgrade-bundle>` and `<relocate/>` entries keyed by the bundle
  identifier, and both plugins have the same `CFBundleIdentifier`, `com.nice-plug.orb-plugin`; a
  relocatable bundle is also updated wherever the Installer finds it, say a build in a project
  folder). The package is plain files at the fixed install path, and a `preinstall` script
  (`scripts/pkg/preinstall`, `$3` the target volume) removes the old VST3 bundle first, so a file
  the new version no longer has is not left inside it, and **removes the old CLAP** (task-278):
  `rm -rf "$3/Library/Audio/Plug-Ins/CLAP/OpenRB-338.clap"`, that one bundle and never the
  folder, then `pkgutil --volume "$3" --forget net.emphased.openrb338.plugin.clap`, so the
  receipt of the earlier release's CLAP package does not keep claiming the gone bundle. A copy in
  `~/Library/Audio/Plug-Ins/CLAP` is not touched (the script runs as root); the welcome page says
  to delete it. `scripts/test-pkg-scripts.sh` runs the script against a scratch volume with a
  stand-in `pkgutil` (the bundles go, neighbors and the CLAP folder stay, the receipt is forgotten;
  no `/Library`), in the `plugin validators` job of `ci.yml`; `package-pkg.sh` was also run on a
  built bundle and the pkg expanded (`pkgutil --expand`) to see the script and the Distribution.
  Checked on the package (`pkgutil --expand`: `relocatable="false"`, no bundle entries, the
  scripts); the user then ran the Installer on macOS 15 (2026-11-17) and it worked (below).
- Unsigned (no Developer ID), like the app: macOS blocks the downloaded pkg the first time;
  right-click > Open (macOS 14 and older) or Open Anyway in System Settings > Privacy & Security
  (15 and newer). The files an Installer package writes are not quarantined (only the pkg is), so
  the bundles need no `xattr` command; they are signed ad hoc only. Verified on macOS 15 after
  the user's install of the pkg (2026-11-17): `xattr -lr` on the installed `OpenRB-338.vst3`
  and `.clap` (the CLAP bundle of that time) shows only `com.apple.provenance`, no `com.apple.quarantine`; `find -name '._*'`
  finds nothing in either; `pkgutil --pkgs` lists `net.emphased.openrb338.plugin.vst3` and
  `.clap`. Local builds on a Mac whose sandbox adds `com.apple.provenance` to every file show
  `._` entries in the pkg's Bom, but they did not land as files. The Destination page offers
  only the whole disk (machine-wide, as built); "for me only" and "specific disk" are greyed
  out, which is accepted.
- No uninstaller: delete the bundle from its folder (`README.txt` says so).

For a manual copy from a `.tar.gz` (which is quarantined when downloaded in a browser; with the
ad hoc signature only, a host can refuse it), remove the flag from the copied bundles:
`sudo xattr -dr com.apple.quarantine /Library/Audio/Plug-Ins/VST3/OpenRB-338.vst3`
(a bundle copied into `/Library` with an admin password is owned by root), or without
`sudo` for the one in `~/Library/Audio/Plug-Ins/VST3/`. Windows may show SmartScreen for the unsigned DLL the first
time a host loads it. The dev tasks do not install into the user's plugin folders.

**Validating.** `scripts/validate-plugin.sh` (after the bundling command above) runs, with
a downloaded release asset pinned by version and SHA-256:
- pluginval 1.0.4 at strictness level 5, no GUI tests, on the `.vst3` (it runs VST3 plugins; it
  is used instead of Steinberg's validator, which has to be built from the SDK with CMake).
It runs on macOS and Linux x86_64 (xvfb for pluginval there). `ci.yml`'s job `plugin validators`
runs it on `ubuntu-22.04` and `macos-latest` on every push and pull request that is not
docs-only, and fails on a validator error. The Windows bundles are not validated (pluginval has no
script here; run `pluginval.exe --validate` by hand). clap-validator was dropped with
the CLAP format (task-278).

## What the system shows for an unsigned download

Nothing is signed or notarized (decided 2026-10-28). Expect:

- macOS (Gatekeeper): a file downloaded in a browser carries the quarantine attribute, and a
  command-line binary or an app from it is blocked ("cannot be opened because the developer
  cannot be verified"). Remove the attribute: `xattr -dr com.apple.quarantine <file or app>`.
  For an app: on macOS 15 (Sequoia) and newer, open it once (it is refused), then System
  Settings > Privacy & Security > Security > "Open Anyway" and confirm (Sequoia removed the
  Control-click > Open bypass for unnotarized apps); on macOS 14 and older, right-click > Open >
  Open once works. Binaries built on the Mac itself and `curl`ed files are not quarantined.
  Apple silicon also requires a signature to run any binary: the linker adds an ad-hoc one to
  what cargo builds, which is enough locally and in the archive. The quarantine of a downloaded
  `.dmg` applies to the app copied out of it (the `README.txt` in the image says the same).
  These Gatekeeper paths were not tried here (no download, and this Mac is not on 15 for a
  quarantined app); only the local launch from the mounted image was.
- Windows (SmartScreen): "Windows protected your PC", "Microsoft Defender SmartScreen prevented
  an unrecognized app from starting": the publisher is shown as "Unknown publisher" (an
  Authenticode certificate would name it). Click "More info", then "Run anyway". It applies to a
  file downloaded in a browser (it carries the Mark of the Web), to the installer, and again to
  `OpenRB-338.exe` and `orb.exe` from the `.zip`. The installer also asks for administrator
  rights (all users, "The Windows installer"), so Windows shows a UAC prompt with "Unknown
  publisher" after SmartScreen. The warning fades with
  SmartScreen's reputation for the file's hash, which a new build per version starts again.
  Right-click the file > Properties > Unblock (or `Unblock-File`) removes the mark.
  This was not tried here (no download on the test machine).
- Linux: nothing; `chmod +x` if the file lost its mode.

## Audio errors and WSL (task-139)

cpal reports a stream error through the error callback and, with ALSA, goes on running the
stream (cpal 0.18.2, `src/host/alsa/mod.rs` `output_stream_worker`: every error but a lost
device is reported and the loop continues). So orb does not stop at an error:
`orb_player::output::Health` fails the stream at once for `DeviceNotAvailable`,
`HostUnavailable` and `StreamInvalidated`. Every other error kind (`Xrun`, `RealtimeDenied`,
`DeviceChanged` and `DeviceBusy` too) never fails on its own; it fails the stream only when the
data callback then stays silent for 500 ms. A silent stop with no error reported at all is not
detected. `orb-play` then ends with the reason; OpenRB-338 shows it once in the message box. The
UI checks on every frame it repaints (during playback), so a device lost while it is idle is
reported on the next frame. Errors are logged at most once per second, with a count; the count
held back at the end of a burst is logged by the poller (`orb-play`, the UI) a second later.

Under WSL the audio goes through WSLg's PulseAudio, reached through ALSA: the default ALSA
device needs the pulse plugin (Debian and Ubuntu: `libasound2-plugins`). That plugin is known
to return `I/O error (5)` from `snd_pcm_avail_delay` now and then; playback should go on with this rule, which is not yet verified under WSL (the
re-check is in task-134).
