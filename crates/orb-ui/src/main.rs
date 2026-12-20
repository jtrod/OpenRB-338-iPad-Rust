//! `OpenRB-338`: the panel window, wired to the real-time player (task-045). The binary has this
//! name (crate `orb-ui`) because the macOS Dock and Activity Monitor show the executable's name.
//!
//! ```text
//! OpenRB-338 [SONG]
//! ```
//! `--help` shows only this. The options below are for developers, tests and screenshots
//! (task-137): hidden from `--help` and the usage text, but they all work (docs/building.md,
//! "OpenRB-338 developer options"):
//!
//! ```text
//! --demo  --size WxH  --ppp S  --browse open|save|export|mod  --about  --info  --audio
//! --midi  --midi-map  --screenshot OUT.png  --play
//! ```
//!
//! `-h` is `--help`; an argument `-psn_...` (Finder on old macOS) is ignored; a bad option prints
//! the usage and exits 2.
//!
//! With a song it opens that song, with the mod it names (looked up in the Mods folder of the
//! settings, `ORB_MOD_DIR`, or the default places of `orb render`); without one the panel starts on
//! a new empty song. The menu bar (task-047, docs/ui_spec.md section 18) opens, saves and exports
//! songs, chooses the mod and sets the Vintage flag and the keyboard mode. The drum machines play
//! the built-in kit "Standard ReBirth", the standard mod orb embeds (`assets/Standard.rbm`), or
//! the song's mod laid over it. `--demo`
//! starts the panel in a lively state with no player (a picture). The window starts maximized;
//! `--size` opens it, not maximized, with that inner size of the panel in points (624x510 is
//! the native size; the window is as high as the menu bar more, for screenshots), `--ppp`
//! overrides the pixel density. `--screenshot` saves the window to a PNG after a few frames and
//! quits. Ctrl/Cmd+O opens the in-app file browser (task-046) to open a song, Ctrl/Cmd+S saves;
//! `--about` starts with the About window open (for screenshots, task-115), `--info` with File >
//! Info's Song Information window (task-117), `--audio` with Options > Audio Output's window
//! (task-191), `--midi` with Options > MIDI Input's window and `--midi-map` with Help > Standard
//! MIDI Mapping's (task-373). `--play` presses Play once the song is open (CPU measurements,
//! task-153).
//! `--browse MODE` starts with the browser open for a mode. The browser's folders are kept in the
//! settings file (`OpenRB-338/OpenRB-338.toml` in the configuration folder, or `$ORB_UI_CONFIG`).

// The Windows release build is a GUI-subsystem program: no console window opens behind the
// panel (task-111). `orb` is not affected (this attribute is in the UI binary only). A debug
// build keeps the console, for `dbg!` and panics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use eframe::egui_wgpu::wgpu::Backends;
use eframe::egui_wgpu::{WgpuError, WgpuSetup, WgpuSetupCreateNew};
use eframe::{Renderer, egui};
use orb_engine::tables::Tables;
use orb_ui::app::{App, Shot};
use orb_ui::browser::Mode;
use orb_ui::layout::{MIN_WINDOW_H, MIN_WINDOW_W, PANEL_H, PANEL_W};
use orb_ui::link::Link;
use orb_ui::menu::MENU_H;
use orb_ui::model::Panel;
use orb_ui::session;
use orb_ui::settings::Settings;

/// The visible help: only the song. The developer options are hidden (task-137).
const USAGE: &str = "usage: OpenRB-338 [SONG]\n\
                     SONG is a ReBirth song (.rbs, RBS 4.x or ReBirth 1.x) to open";

/// The command line, parsed.
#[derive(Debug, PartialEq)]
struct Args {
    demo: bool,
    about: bool,
    info: bool,
    /// `--audio`: start with the Audio Output window open (task-191).
    audio: bool,
    /// `--midi`: start with the MIDI Input window open (task-373).
    midi: bool,
    /// `--midi-map`: start with the Standard MIDI Mapping window open (task-373).
    midi_map: bool,
    /// `--play`: press Play once the song is open (CPU measurements, task-153).
    play: bool,
    size: [f32; 2],
    sized: bool,
    ppp: Option<f32>,
    shot: Option<PathBuf>,
    song: Option<PathBuf>,
    browse: Option<Mode>,
    debug_panic: Option<DebugPanic>,
}

/// Where `--debug-panic` panics on purpose (task-157): tests of the crash hook.
#[derive(Debug, PartialEq, Clone, Copy)]
enum DebugPanic {
    /// On the main thread at the start, before any window (runs with no display).
    Start,
    /// On the main thread, once the window is up.
    Window,
    /// On another thread, half a second after the window is up.
    Thread,
}

/// What the command line asks instead of running the app.
#[derive(Debug, PartialEq)]
enum Exit {
    /// `--help`: print the usage, exit 0.
    Help,
    /// A bad option or value: print the usage, exit 2.
    Bad,
}

/// Parses the arguments after the program name. `-psn_...` (Finder on old macOS) is ignored.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, Exit> {
    let mut r = Args {
        demo: false,
        about: false,
        info: false,
        audio: false,
        midi: false,
        midi_map: false,
        play: false,
        size: [PANEL_W, PANEL_H],
        sized: false,
        ppp: None,
        shot: None,
        song: None,
        browse: None,
        debug_panic: None,
    };
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--help" | "-h" => return Err(Exit::Help),
            "--demo" => r.demo = true,
            "--about" => r.about = true,
            "--info" => r.info = true,
            "--audio" => r.audio = true,
            "--midi" => r.midi = true,
            "--midi-map" => r.midi_map = true,
            "--play" => r.play = true,
            "--debug-panic" => r.debug_panic = Some(DebugPanic::Start),
            "--debug-panic-window" => r.debug_panic = Some(DebugPanic::Window),
            "--debug-panic-thread" => r.debug_panic = Some(DebugPanic::Thread),
            "--size" => {
                let v = args.next().ok_or(Exit::Bad)?;
                let (w, h) = v.split_once('x').ok_or(Exit::Bad)?;
                r.size = [
                    w.parse().map_err(|_| Exit::Bad)?,
                    h.parse().map_err(|_| Exit::Bad)?,
                ];
                r.sized = true;
            }
            "--ppp" => r.ppp = Some(args.next().and_then(|v| v.parse().ok()).ok_or(Exit::Bad)?),
            "--screenshot" => r.shot = Some(args.next().ok_or(Exit::Bad)?.into()),
            "--browse" => {
                r.browse = Some(match args.next().as_deref() {
                    Some("open") => Mode::OpenSong,
                    Some("save") => Mode::SaveSong,
                    Some("export") => Mode::Export,
                    Some("mod") => Mode::ChooseMod,
                    _ => return Err(Exit::Bad),
                })
            }
            s if s.starts_with("-psn_") => {}
            s if !s.starts_with('-') && r.song.is_none() => r.song = Some(s.into()),
            _ => return Err(Exit::Bad),
        }
    }
    Ok(r)
}

fn usage(e: Exit) -> ! {
    match e {
        Exit::Help => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Exit::Bad => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
}

/// Gives a GUI-subsystem process the console of the program that started it (task-111).
///
/// Such a process has no console, so `eprintln!` (the usage text, a song that does not open, the
/// audio error) goes nowhere. When it is started from `cmd` or PowerShell, this attaches to that
/// console and points the standard output and error at it, unless they were redirected (a file
/// or a pipe stays as it is). Started from the Start menu or Explorer there is no parent
/// console and nothing happens. What stays lost: `cmd` does not wait for a GUI program, so the
/// prompt comes back at once and the text appears over it; `start /wait OpenRB-338.exe` waits.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console() {
    use std::fs::OpenOptions;
    use std::os::windows::io::IntoRawHandle;

    type Handle = *mut core::ffi::c_void;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn GetStdHandle(std_handle: u32) -> Handle;
        fn SetStdHandle(std_handle: u32, handle: Handle) -> i32;
    }
    // SAFETY: plain Win32 calls; the handle given to SetStdHandle is leaked on purpose, it must
    // live as long as the process.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = GetStdHandle(id);
            // none (null) or invalid (-1): not redirected, so use the console
            if (h.is_null() || h as isize == -1)
                && let Ok(f) = OpenOptions::new().write(true).open("CONOUT$")
            {
                SetStdHandle(id, f.into_raw_handle());
            }
        }
    }
}

fn main() -> eframe::Result {
    // `ORB_UI_START_STATS` counts from here (task-179)
    let _ = orb_ui::app::PROCESS_START.set(std::time::Instant::now());
    #[cfg(all(windows, not(debug_assertions)))]
    attach_parent_console();
    // before anything that can panic: a panic writes a crash log and shows a box (task-157)
    orb_ui::crash::install(orb_ui::about::VERSION);
    let Args {
        demo,
        about,
        info,
        audio,
        midi,
        midi_map,
        play,
        size,
        sized,
        ppp,
        shot,
        song,
        browse,
        debug_panic,
    } = parse_args(std::env::args().skip(1)).unwrap_or_else(|e| usage(e));
    if debug_panic == Some(DebugPanic::Start) {
        panic!("--debug-panic: a deliberate panic");
    }

    let panel = if demo { Panel::demo() } else { Panel::new() };
    let mut link = None;
    let mut app_samples = None;
    let mut startup = None;
    // errors of the start, shown in the message box once the app is up (task-130)
    let mut start_errors: Vec<String> = Vec::new();
    // the settings, read before the audio opens: the saved Audio Output choice (task-191)
    let settings = Settings::load();
    // owns the audio stream for the whole run
    let mut controller = None;
    // what the start tells in the status line
    let mut start_notes: Vec<String> = Vec::new();
    if !demo {
        let samples = Some(rbm::standard::builtin_samples());
        app_samples = samples.clone();
        let (l, audio) = Link::new(Arc::new(Tables::new()), samples.clone());
        // The song named on the command line is opened by the app (with its mod).
        if let Some(path) = &song {
            match session::open_song(path) {
                Ok(o) => startup = Some((path.clone(), o)),
                // the app starts on the new song, with the error in its message box
                Err(e) => {
                    eprintln!("OpenRB-338: {e}");
                    start_errors.push(e);
                }
            }
        }
        let (c, events) = orb_player::control::Controller::start(audio, settings.audio.request());
        for e in events {
            match e {
                orb_player::control::Event::Note(n) => {
                    eprintln!("OpenRB-338: {n}");
                    start_notes.push(n);
                }
                // the one failure at the launch is an error the user expects to hear of: the
                // box. Later audio errors repeat: `App::notify`.
                orb_player::control::Event::Error(e) => {
                    eprintln!("OpenRB-338: {e}");
                    start_errors.push(e);
                }
            }
        }
        if let Some(s) = c.stream() {
            eprintln!(
                "OpenRB-338: audio on {} {} ({} Hz{}, {} channels, {}, {})",
                s.driver,
                s.device,
                s.config.sample_rate,
                if s.resampled {
                    ", resampled from 44100"
                } else {
                    ""
                },
                s.config.channels,
                s.format,
                s.buffer_text()
            );
        }
        controller = Some(c);
        link = Some(l);
    }

    // The app is made by the first window that opens. It sits in a cell the attempts share: a
    // renderer that fails before eframe calls it leaves it there for the next one (task-328).
    let make_app: Rc<RefCell<Option<eframe::AppCreator<'static>>>> =
        Rc::new(RefCell::new(Some(Box::new(move |cc| {
            // always dark, whatever the system theme (task-127; `App::show` keeps it)
            cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
            // ORB_GPU_INFO=1 prints the renderer and the adapter it uses
            // (scripts/appimage-smoke.sh)
            if std::env::var_os("ORB_GPU_INFO").is_some_and(|v| v == "1") {
                print_gpu_info(cc);
            }
            if let Some(ppp) = ppp {
                cc.egui_ctx.set_pixels_per_point(ppp);
            }
            match debug_panic {
                Some(DebugPanic::Window) => panic!("--debug-panic-window: a deliberate panic"),
                Some(DebugPanic::Thread) => {
                    std::thread::Builder::new()
                        .name("debug-panic".into())
                        .spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(500));
                            panic!("--debug-panic-thread: a deliberate panic");
                        })
                        .expect("spawn the debug thread");
                }
                Some(DebugPanic::Start) | None => {}
            }
            let shot = shot.map(Shot::new);
            let mut app = match link {
                Some(l) => App::with_link(panel, l, shot),
                None => App::new(panel, shot),
            };
            app.clipboard = orb_ui::clipboard::Clipboard::System;
            app.samples = app_samples;
            app.audio = controller;
            app.menu = true;
            app.enable_logo_anim();
            app.settings = settings;
            if let Some(n) = start_notes.pop() {
                app.status = Some(n);
            }
            // the MIDI input with the saved choice (task-373); a message wakes the window
            match orb_player::midi_in::midir_backend::Midir::new() {
                Ok(b) => {
                    let ctx = cc.egui_ctx.clone();
                    app.start_midi(Box::new(b), Some(Arc::new(move || ctx.request_repaint())));
                }
                Err(e) => app.midi_unavailable(&e),
            }
            // the song (or the new empty song) and its mod's startup sound; nothing in the demo,
            // which has no player
            // (the errors of the start are one box)
            app.action(|app| {
                app.start(startup);
                for e in start_errors {
                    app.fail(e);
                }
            });
            if let Some(mode) = browse {
                app.open_browser(mode);
            }
            if about {
                app.show_about();
            }
            if info {
                app.show_info();
            }
            if audio {
                app.show_audio();
            }
            if midi {
                app.show_midi();
            }
            if midi_map {
                app.show_midi_help();
            }
            if play {
                app.panel.press("transport.play", 0.0);
            }
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }))));

    let renderers = renderers(std::env::var("ORB_RENDERER").ok().as_deref()).unwrap_or_else(|w| {
        eprintln!("OpenRB-338: {w}");
        DEFAULT_RENDERERS.to_vec()
    });
    let mut failed: Vec<(Renderer, eframe::Error)> = Vec::new();
    for (n, &renderer) in renderers.iter().enumerate() {
        let cell = Rc::clone(&make_app);
        let result = eframe::run_native(
            "OpenRB-338",
            native_options(renderer, size, sized),
            Box::new(move |cc| {
                let make = cell.borrow_mut().take().expect("the app is made once");
                make(cc)
            }),
        );
        match result {
            Ok(()) => {
                // The window is closed, the settings are saved and the player has stopped: App
                // and its Controller (the stream) were dropped inside run_native. When an ASIO
                // driver was loaded the process ends without the DLLs' detach calls (task-193).
                orb_ui::crash::terminate_if_asio_was_used(0);
                return Ok(());
            }
            Err(e) => {
                let next = renderers.get(n + 1).copied();
                let retry = next.is_some() && retries(&e, make_app.borrow().is_none());
                if let (true, Some(next)) = (retry, next) {
                    eprintln!(
                        "OpenRB-338: the {} renderer could not open the window ({e}); trying {}",
                        renderer_name(renderer),
                        renderer_name(next)
                    );
                }
                failed.push((renderer, e));
                if !retry {
                    break;
                }
            }
        }
    }
    report_start_error(&failed);
    // the report is the one message; returning the error would print it a second time
    orb_ui::crash::end_process(1)
}

/// The renderers tried in turn when `ORB_RENDERER` is not set: wgpu (Metal, DX12, Vulkan or
/// GL), then OpenGL through glow when wgpu cannot start (task-328; macOS 11 on an old Mac:
/// "Parent device is lost"). On every desktop system: glow is a fallback only.
const DEFAULT_RENDERERS: [Renderer; 2] = [Renderer::Wgpu, Renderer::Glow];

/// The renderers to try, from `ORB_RENDERER`: unset or empty the default order, `wgpu` or
/// `glow` (any case) that one alone. Anything else is the warning to print (and the default
/// is used).
fn renderers(var: Option<&str>) -> Result<Vec<Renderer>, String> {
    match var.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") => Ok(DEFAULT_RENDERERS.to_vec()),
        Some("wgpu") => Ok(vec![Renderer::Wgpu]),
        Some("glow" | "gl" | "opengl") => Ok(vec![Renderer::Glow]),
        Some(_) => Err(format!(
            "ORB_RENDERER={} is not wgpu or glow; trying wgpu, then glow",
            var.unwrap_or_default()
        )),
    }
}

/// Whether a failed start tries the next renderer: a wgpu error (no adapter, no surface, the
/// device lost, ...) before the app was made. Once the app was made the window ran, and its
/// state (the player, the song) is gone with it; other errors (winit, the app's own) are not
/// the renderer's.
fn retries(e: &eframe::Error, app_made: bool) -> bool {
    !app_made && matches!(e, eframe::Error::Wgpu(_))
}

fn renderer_name(r: Renderer) -> &'static str {
    match r {
        Renderer::Wgpu => "wgpu",
        Renderer::Glow => "OpenGL (glow)",
    }
}

/// The window's options for a renderer. The window starts maximized; an explicit --size opens
/// at that size instead.
fn native_options(renderer: Renderer, size: [f32; 2], sized: bool) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title("OpenRB-338")
        .with_app_id("OpenRB-338")
        .with_icon(Arc::new(orb_ui::art::app_icon(256)))
        // the menu bar is above the panel
        .with_inner_size([size[0], size[1] + MENU_H])
        // The minimum holds every window the user cannot resize (task-297; was half the panel,
        // decision task-040).
        .with_min_inner_size([MIN_WINDOW_W, MIN_WINDOW_H])
        .with_maximized(!sized);
    let mut options = eframe::NativeOptions {
        viewport,
        renderer,
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = wgpu_setup();
    options
}

/// `ORB_GPU_INFO=1`: the renderer, then wgpu's adapter (`gpu: BACKEND TYPE NAME`, which
/// scripts/appimage-smoke.sh reads) or OpenGL's strings (`gl: VENDOR, RENDERER, VERSION`).
fn print_gpu_info(cc: &eframe::CreationContext) {
    if let Some(rs) = &cc.wgpu_render_state {
        eprintln!("renderer: wgpu");
        let i = rs.adapter.get_info();
        eprintln!("gpu: {:?} {:?} {}", i.backend, i.device_type, i.name);
    } else if let Some(gl) = &cc.gl {
        use eframe::glow::HasContext as _;
        eprintln!("renderer: glow");
        // SAFETY: the context is current on this thread while eframe makes the app, and the
        // three names are valid glGetString parameters.
        let [vendor, name, version] = [
            eframe::glow::VENDOR,
            eframe::glow::RENDERER,
            eframe::glow::VERSION,
        ]
        .map(|p| unsafe { gl.get_parameter_string(p) });
        eprintln!("gl: {vendor}, {name}, {version}");
    }
}

/// The WGPU_BACKEND hint for a wgpu error that found no adapter or surface for the backends
/// asked for.
fn backend_hint(e: &eframe::Error) -> Option<&'static str> {
    matches!(
        e,
        eframe::Error::Wgpu(WgpuError::RequestAdapterError(_) | WgpuError::CreateSurfaceError(_))
    )
    .then_some(concat!(
        "No graphics adapter was found for the backends tried. The WGPU_BACKEND ",
        "environment variable picks the graphics backend: vulkan, gl or dx12 (Windows ",
        "uses dx12 by default)."
    ))
}

/// What the user is told when the window cannot be made: eframe's error of each renderer
/// tried, and for a wgpu error that found no adapter how to pick another backend.
fn start_error_text(failed: &[(Renderer, eframe::Error)]) -> String {
    let mut text = String::from("OpenRB-338 could not open its window");
    match failed {
        [] => text.push('.'),
        [(_, e)] => text.push_str(&format!(": {e}")),
        _ => {
            text.push('.');
            for (r, e) in failed {
                text.push_str(&format!("\n\nWith {}: {e}", renderer_name(*r)));
            }
        }
    }
    for hint in failed.iter().filter_map(|(_, e)| backend_hint(e)) {
        text.push_str("\n\n");
        text.push_str(hint);
    }
    if failed.len() > 1 {
        text.push_str(concat!(
            "\n\nThe ORB_RENDERER environment variable (wgpu or glow) tries one renderer ",
            "only."
        ));
    }
    text
}

/// Prints `start_error_text` and shows it in a box (a release build on Windows has no console;
/// `ORB_UI_NO_CRASH_DIALOG` turns the box off).
fn report_start_error(failed: &[(Renderer, eframe::Error)]) {
    let text = start_error_text(failed);
    eprintln!("{text}");
    if !orb_ui::crash::no_dialog() {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("OpenRB-338")
            .set_description(text)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// The wgpu backends to ask for: `WGPU_BACKEND` when set, else DX12 only on Windows (Intel's
/// Vulkan driver, igvk64.dll, crashes at startup while wgpu enumerates it; issue #10) and
/// egui-wgpu's own `PRIMARY | GL` elsewhere.
fn wgpu_backends(from_env: Option<Backends>, windows: bool) -> Backends {
    from_env.unwrap_or(if windows {
        Backends::DX12
    } else {
        Backends::PRIMARY | Backends::GL
    })
}

/// egui-wgpu's default setup, with the backends of `wgpu_backends`.
fn wgpu_setup() -> WgpuSetup {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends =
        wgpu_backends(Backends::from_env(), cfg!(target_os = "windows"));
    WgpuSetup::CreateNew(setup)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_adapter() -> eframe::Error {
        eframe::Error::Wgpu(WgpuError::RequestAdapterError(
            eframe::wgpu::RequestAdapterError::NotFound {
                active_backends: Backends::DX12,
                requested_backends: Backends::DX12,
                supported_backends: Backends::DX12,
                no_fallback_backends: Backends::empty(),
                no_adapter_backends: Backends::DX12,
                incompatible_surface_backends: Backends::empty(),
            },
        ))
    }

    /// The error of the Big Sur report (task-328): "WGPU error: Parent device is lost".
    fn device_lost() -> eframe::Error {
        use eframe::wgpu::wgc;
        let e = wgc::instance::RequestDeviceError::Device(wgc::device::DeviceError::Lost);
        eframe::Error::Wgpu(WgpuError::RequestDeviceError(e.into()))
    }

    #[test]
    fn the_device_lost_text_is_the_reported_one() {
        assert_eq!(
            device_lost().to_string(),
            "WGPU error: Parent device is lost"
        );
    }

    #[test]
    fn only_a_no_adapter_error_names_wgpu_backend() {
        let e = eframe::Error::Wgpu(WgpuError::CustomNativeAdapterSelectionError("x".into()));
        let t = start_error_text(&[(Renderer::Wgpu, e)]);
        assert!(t.contains("could not open its window: "), "{t}");
        assert!(!t.contains("WGPU_BACKEND"), "{t}");
        assert!(!t.contains("ORB_RENDERER"), "{t}");
        assert!(start_error_text(&[(Renderer::Wgpu, no_adapter())]).contains("WGPU_BACKEND"));
    }

    #[test]
    fn a_wgpu_error_before_the_app_retries_with_glow() {
        assert!(retries(&no_adapter(), false));
        assert!(retries(&device_lost(), false));
        let custom = eframe::Error::Wgpu(WgpuError::CustomNativeAdapterSelectionError("x".into()));
        assert!(retries(&custom, false));
        // once the app was made its window ran: no second window
        assert!(!retries(&device_lost(), true));
        // not the renderer's
        assert!(!retries(&eframe::Error::AppCreation("x".into()), false));
    }

    #[test]
    fn both_errors_are_in_the_text_when_both_fail() {
        let glow = eframe::Error::NoGlutinConfigs(Default::default(), "no OpenGL".into());
        let t = start_error_text(&[(Renderer::Wgpu, device_lost()), (Renderer::Glow, glow)]);
        assert!(
            t.starts_with("OpenRB-338 could not open its window.\n\nWith wgpu: "),
            "{t}"
        );
        assert!(t.contains(&device_lost().to_string()), "{t}");
        assert!(t.contains("\n\nWith OpenGL (glow): "), "{t}");
        assert!(t.contains("no OpenGL"), "{t}");
        assert!(t.contains("ORB_RENDERER"), "{t}");
        assert!(!t.contains("WGPU_BACKEND"), "{t}");
        // no adapter: the backend hint once
        let glow = eframe::Error::NoGlutinConfigs(Default::default(), "none".into());
        let t = start_error_text(&[(Renderer::Wgpu, no_adapter()), (Renderer::Glow, glow)]);
        assert_eq!(t.matches("WGPU_BACKEND").count(), 1, "{t}");
    }

    #[test]
    fn orb_renderer_picks_one_or_the_default_order() {
        let both = vec![Renderer::Wgpu, Renderer::Glow];
        assert_eq!(renderers(None), Ok(both.clone()));
        assert_eq!(renderers(Some("")), Ok(both));
        assert_eq!(renderers(Some("wgpu")), Ok(vec![Renderer::Wgpu]));
        assert_eq!(renderers(Some("GLOW")), Ok(vec![Renderer::Glow]));
        assert_eq!(renderers(Some(" gl ")), Ok(vec![Renderer::Glow]));
        assert!(
            renderers(Some("metal"))
                .unwrap_err()
                .contains("ORB_RENDERER=metal")
        );
    }

    #[test]
    fn backends_default_is_dx12_on_windows_and_the_env_wins() {
        assert_eq!(wgpu_backends(None, true), Backends::DX12);
        assert_eq!(wgpu_backends(None, false), Backends::PRIMARY | Backends::GL);
        assert_eq!(
            wgpu_backends(Some(Backends::VULKAN), true),
            Backends::VULKAN
        );
        assert_eq!(wgpu_backends(Some(Backends::GL), false), Backends::GL);
    }

    fn parse(a: &[&str]) -> Result<Args, Exit> {
        parse_args(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn no_arguments_is_the_new_song() {
        let a = parse(&[]).unwrap();
        assert_eq!(a.song, None);
        assert!(
            !a.demo
                && !a.about
                && !a.info
                && !a.audio
                && !a.midi
                && !a.midi_map
                && !a.sized
                && !a.play
        );
        assert_eq!(a.size, [PANEL_W, PANEL_H]);
    }

    #[test]
    fn help_is_exit_0_and_a_bad_option_is_exit_2() {
        assert_eq!(parse(&["--help"]), Err(Exit::Help));
        assert_eq!(parse(&["-h"]), Err(Exit::Help));
        assert_eq!(parse(&["song.rbs", "--help"]), Err(Exit::Help));
        for bad in [
            &["--nope"][..],
            &["-x"],
            &["--size"],
            &["--size", "10"],
            &["--size", "axb"],
            &["--ppp", "x"],
            &["--screenshot"],
            &["--browse", "other"],
            &["a.rbs", "b.rbs"],
        ] {
            assert_eq!(parse(bad), Err(Exit::Bad), "{bad:?}");
        }
    }

    #[test]
    fn the_hidden_options_still_parse() {
        let a = parse(&[
            "--demo",
            "--size",
            "300x200",
            "--ppp",
            "2",
            "--browse",
            "export",
            "--about",
            "--info",
            "--audio",
            "--midi",
            "--midi-map",
            "--screenshot",
            "out.png",
            "--play",
        ])
        .unwrap();
        assert!(
            a.demo && a.about && a.info && a.audio && a.midi && a.midi_map && a.sized && a.play
        );
        assert_eq!(a.size, [300.0, 200.0]);
        assert_eq!(a.ppp, Some(2.0));
        assert_eq!(a.browse, Some(Mode::Export));
        assert_eq!(a.shot, Some("out.png".into()));
    }

    #[test]
    fn the_song_is_a_path_with_spaces_and_psn_is_ignored() {
        let a = parse(&["-psn_0_12345", "/my songs/a b.rbs"]).unwrap();
        assert_eq!(a.song, Some("/my songs/a b.rbs".into()));
        let a = parse(&["-psn_0_12345"]).unwrap();
        assert_eq!(a.song, None);
    }

    #[test]
    fn the_usage_shows_only_the_song() {
        assert!(USAGE.contains("[SONG]"));
        for hidden in [
            "--demo",
            "--size",
            "--ppp",
            "--browse",
            "--screenshot",
            "--about",
            "--info",
            "--audio",
            "--play",
        ] {
            assert!(!USAGE.contains(hidden), "{hidden}");
        }
    }
}
