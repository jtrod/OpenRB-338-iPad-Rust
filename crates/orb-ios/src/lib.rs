//! The iPad app's Rust side: the
//! engine and the real-time player behind a small C interface for Swift
//! (`include/orb_ios.h`).
//!
//! Two handles, one per thread, as `orb-player` splits the player:
//!
//! - [`OrbApp`] lives on the main thread: upstream's panel app (`orb_ui::app::App`) with its link
//!   to the player, the garbage the audio thread hands back.
//! - [`OrbAudio`] lives on the audio thread: [`orb_audio_render`] is the whole body of the audio
//!   unit's render block. It takes no lock and does not allocate.
//!
//! The app makes an [`OrbApp`] with [`orb_app_new`] (a new song with the desktop's template),
//! then moves the audio half out with [`orb_app_take_audio`] once it knows the device's sample
//! rate. What the audio thread reports (resampler errors, overruns) reaches the main thread
//! through the player's snapshot and an atomic counter, never by reading [`OrbAudio`].

pub mod touch;
pub mod view;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use std::path::Path;

use orb_engine::tables::Tables;
use orb_player::resample::Resample;
use orb_player::{Audio, Command, RATE};
use orb_ui::app::App;
use orb_ui::link::{Link, Port};
use orb_ui::model::Panel;

/// The frames rendered per inner step of [`orb_audio_render`]; a render call of any size is
/// split into steps of at most this many frames.
const STEP_FRAMES: usize = 512;

/// The main thread's handle: upstream's panel app ([`orb_ui::app::App`]), which owns the
/// link to the player, as the desktop binary makes it.
pub struct OrbApp {
    ui: App,
    /// The audio half until [`orb_app_take_audio`] moves it out.
    audio: Option<Audio>,
    /// Shared with [`OrbAudio::overruns`].
    overruns: Arc<AtomicU64>,
    /// The touches Swift forwarded since the last pass ([`touch`]).
    touches: touch::Touches,
    /// The layer the panel was drawn in by the last pass.
    panel_layer: Option<egui::LayerId>,
}

/// The audio thread's handle.
pub struct OrbAudio {
    audio: Audio,
    /// `None` when the device runs at 44.1 kHz.
    resample: Option<Resample>,
    /// Interleaved stereo for one step.
    scratch: Box<[f32; 2 * STEP_FRAMES]>,
    /// The device's rate, for the time a render call's frames last.
    rate: u32,
    /// Render calls that took longer than the audio they produced: the device would have
    /// played a gap had it asked for the next buffer at once.
    overruns: Arc<AtomicU64>,
}

impl OrbApp {
    /// The panel app on the built-in kit, started as the desktop binary starts it: a new song
    /// with the template's four patterns in A1 (`orb_ui::template`), so Play is heard without
    /// a song file. No menu bar: the iPad's screens are native.
    pub fn new() -> Self {
        let samples = rbm::standard::builtin_samples();
        let (link, audio) = Link::new(Arc::new(Tables::new()), Some(samples.clone()));
        let mut ui = App::with_link(Panel::new(), link, None);
        ui.samples = Some(samples);
        ui.menu = false;
        ui.action(|app| app.start(None));
        OrbApp {
            ui,
            audio: Some(audio),
            overruns: Arc::default(),
            touches: touch::Touches::default(),
            panel_layer: None,
        }
    }

    /// The player behind the panel.
    pub fn port(&mut self) -> &mut dyn Port {
        self.ui
            .link
            .as_mut()
            .expect("the app is made with a link")
            .player()
    }

    /// Opens the song file at `path` as the panel's File > Open does; an error goes to the
    /// panel's message box. Unsaved changes are not asked about here: the app asks before it
    /// calls.
    pub fn open_song(&mut self, path: &Path) {
        let before = self.ui.errors.len();
        self.ui.open_now(path);
        self.reword(before, path, &file_name(path));
    }

    /// The messages added since the message box held `before` of them, and the status line,
    /// in the iPad's words: `path`, deep in the app's container, becomes `name`, and the
    /// library replaces the desktop's Mods menu.
    fn reword(&mut self, before: usize, path: &Path, name: &str) {
        let full = path.display().to_string();
        for e in self.ui.errors.iter_mut().skip(before) {
            *e = e.replace(&full, name).replace(
                "Choose it in the Mods menu.",
                "Add it to the library's Mods to hear it.",
            );
        }
        if let Some(s) = &mut self.ui.status {
            *s = s.replace(&full, name);
        }
    }

    /// Whether the song has changes that are not saved.
    pub fn is_modified(&self) -> bool {
        self.ui.doc.modified
    }

    /// The song's file, `None` for a new song.
    pub fn song_path(&self) -> Option<&Path> {
        self.ui.doc.path.as_deref()
    }

    /// The song's name: its file's name, or "Untitled".
    pub fn song_name(&self) -> String {
        self.ui.doc.name()
    }

    /// Save: writes the song to its file. False, with nothing written, for a song with no
    /// file (the app asks for a name and calls [`OrbApp::save_to`]) or when the write fails
    /// (the message box says why).
    pub fn save(&mut self) -> bool {
        match self.ui.doc.path.clone() {
            Some(p) => self.save_to(&p),
            None => false,
        }
    }

    /// Writes the song to `path` as the desktop's Save does (ReBirth 2.x, through a `.tmp`
    /// file renamed over the target); the song then belongs to `path` and is not modified.
    /// False when the write fails: the message box says why, naming the file only, and the song
    /// keeps its changes.
    pub fn save_to(&mut self, path: &Path) -> bool {
        let before = self.ui.errors.len();
        // upstream says "Saved <path>" only when the save worked
        self.ui.status = None;
        self.ui.save_to(path);
        let saved = self.ui.status.is_some();
        self.reword(before, path, &file_name(path));
        saved
    }

    /// Replaces the song with the one the app starts with: the template's patterns on the
    /// built-in kit, Untitled, not modified (the desktop's File > New, without its question).
    pub fn new_song(&mut self) {
        self.ui.new_now();
    }

    /// Writes the song as Save would to `path`, without changing the song: it keeps its file
    /// and its unsaved changes (the recovery copy). False when the write fails.
    pub fn write_copy(&mut self, path: &Path) -> bool {
        let written = self
            .ui
            .song_bytes()
            .and_then(|b| orb_ui::session::write_file(path, &b));
        match written {
            Ok(()) => true,
            Err(e) => {
                let before = self.ui.errors.len();
                self.ui.fail(e);
                self.reword(before, path, &file_name(path));
                false
            }
        }
    }

    /// Opens the recovery copy at `copy` as the song with unsaved changes whose file is
    /// `original` (none for a song that had no file). False when the copy cannot be opened:
    /// the song stays as it was and the message box says why.
    pub fn restore(&mut self, copy: &Path, original: Option<&Path>) -> bool {
        let before = self.ui.errors.len();
        self.ui.open_now(copy);
        let name = original.map_or_else(|| "Untitled".into(), file_name);
        self.reword(before, copy, &format!("The unsaved changes to {name}"));
        if self.ui.doc.path.as_deref() != Some(copy) {
            return false;
        }
        self.ui.doc.path = original.map(Path::to_path_buf);
        self.ui.doc.modified = true;
        true
    }

    /// Plays the mod at `path` as the desktop's choice of a mod does (the browser's "Choose
    /// mod", then `use_kit`), with the browser's check first: a mod that is not recrypted, or
    /// no mod at all, goes to the panel's message box and the kit stays as it was.
    pub fn open_mod(&mut self, path: &Path) {
        use orb_ui::browser::ModStatus;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        match ModStatus::of(path) {
            ModStatus::Ready => self.ui.use_kit(orb_cli::mods::Kit::Mod(path.to_path_buf())),
            ModStatus::NeedsRecrypt => self.ui.fail(format!(
                "{name}: this mod is not recrypted. Recrypt it on the Mac with `orb mod recrypt \
                 --rb20ful RB20FUL.DAT \"{name}\" -o OUT.rbm` and add OUT.rbm to the library."
            )),
            ModStatus::Invalid(e) => self.ui.fail(format!("{name}: not a mod: {e}")),
        }
    }

    /// Makes `dir` the folder where a song's mod is looked up by name (the desktop's Mods
    /// folder). Kept in memory only: the iPad app writes no settings file.
    pub fn set_mods_dir(&mut self, dir: &Path) {
        self.ui.settings.set_mods_dir(Some(dir.to_path_buf()));
    }

    /// Sends a transport command the way the panel's own go (the panel follows it from the
    /// next snapshot).
    pub fn send(&mut self, c: Command) {
        if let Some(l) = &mut self.ui.link {
            l.send([c]);
        }
    }

    /// Frees what the audio thread handed back (also while no frame is drawn, in the
    /// background) and reports whether the song plays.
    pub fn tick(&mut self) -> bool {
        let p = self.port();
        p.collect_garbage();
        p.snapshot().playing
    }

    /// Draws the panel into `ui`, the root of an egui pass.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.panel_layer = Some(ui.layer_id());
        self.ui.show(ui);
    }

    /// Queues a touch for the next pass: `id` stays the same from the touch's start to its end
    /// or cancel; `pos` is in points.
    pub fn touch(&mut self, id: u64, phase: egui::TouchPhase, pos: egui::Pos2) {
        self.touches.push(id, phase, pos);
    }

    /// One egui pass of the panel on `ctx` for a screen of `size` points at `now` seconds,
    /// with the touches queued since the last pass. The renderer paints what it returns.
    pub fn run_pass(
        &mut self,
        ctx: &egui::Context,
        size: egui::Vec2,
        now: f64,
    ) -> egui::FullOutput {
        orb_ui::controller::enable_touch(ctx);
        let events = self
            .touches
            .take_events(|p| ctx.layer_id_at(p), self.panel_layer);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(now),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| self.show(ui))
    }

    /// Render calls that went silent because the resampler failed (the snapshot's count).
    pub fn output_errors(&mut self) -> u64 {
        self.port().snapshot().output_errors
    }

    /// The frames the engine has rendered (at 44.1 kHz) since the app started: it advances
    /// only while the audio unit pulls, so it shows whether the output runs.
    pub fn frames(&mut self) -> u64 {
        self.port().snapshot().frames
    }

    /// Render calls that took longer than the audio they produced.
    pub fn overruns(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    /// The audio half for a device at `rate` Hz; `None` after the first call, or when the
    /// resampler cannot be made for `rate`.
    pub fn take_audio(&mut self, rate: u32) -> Option<OrbAudio> {
        let audio = self.audio.take()?;
        OrbAudio::new(audio, rate, self.overruns.clone())
    }
}

/// The last part of `path`, for messages.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Default for OrbApp {
    fn default() -> Self {
        Self::new()
    }
}

impl OrbAudio {
    /// The render side of `audio` for a device at `rate` Hz, counting overruns into
    /// `overruns`; `None` when the resampler cannot be made for `rate`.
    pub fn new(audio: Audio, rate: u32, overruns: Arc<AtomicU64>) -> Option<Self> {
        let resample = if rate == RATE {
            None
        } else {
            Some(Resample::new(rate).ok()?)
        };
        Some(OrbAudio {
            audio,
            resample,
            scratch: Box::new([0.0; 2 * STEP_FRAMES]),
            rate,
            overruns,
        })
    }

    /// Fills `left` and `right` (the same length) at the device's rate.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let start = Instant::now();
        let frames = left.len().min(right.len());
        self.fill(&mut left[..frames], &mut right[..frames]);
        let lasts = frames as f64 / self.rate as f64;
        if start.elapsed().as_secs_f64() > lasts {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn fill(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len();
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(STEP_FRAMES);
            let s = &mut self.scratch[..2 * n];
            let ok = match &mut self.resample {
                None => {
                    self.audio.render_f32(s);
                    true
                }
                Some(r) => r.pull(&mut self.audio, s),
            };
            if !ok {
                // the snapshot's output_errors, as the desktop output counts it
                self.audio.output_error();
                left[at..frames].fill(0.0);
                right[at..frames].fill(0.0);
                return;
            }
            for (k, lr) in s.as_chunks::<2>().0.iter().enumerate() {
                left[at + k] = lr[0];
                right[at + k] = lr[1];
            }
            at += n;
        }
    }
}

// The C interface. Every pointer argument must be one this library returned and not yet freed,
// or a buffer of the stated length; the header says the same for Swift.

/// A new player on the built-in kit with a new song. Free it with [`orb_app_free`].
#[unsafe(no_mangle)]
pub extern "C" fn orb_app_new() -> *mut OrbApp {
    Box::into_raw(Box::new(OrbApp::new()))
}

/// Frees an [`OrbApp`]. Null is ignored.
///
/// # Safety
/// `app` is null or from [`orb_app_new`], not freed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_free(app: *mut OrbApp) {
    if !app.is_null() {
        drop(unsafe { Box::from_raw(app) });
    }
}

/// Opens the song file at `path` (UTF-8, NUL-terminated) as the panel's File > Open does; an
/// error shows in the panel's message box.
///
/// # Safety
/// `app` is live; `path` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_open_song(app: *mut OrbApp, path: *const std::ffi::c_char) {
    let app = unsafe { &mut *app };
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    if let Ok(p) = path.to_str() {
        app.open_song(Path::new(p));
    }
}

/// `s` into `buf` of `len` bytes, NUL-terminated and cut to fit; returns the length of `s` in
/// bytes (without the NUL), so a caller sees when it was cut.
///
/// # Safety
/// `buf` is null with `len` 0, or holds `len` bytes.
unsafe fn copy_out(s: &str, buf: *mut std::ffi::c_char, len: usize) -> usize {
    if !buf.is_null() && len > 0 {
        let mut n = s.len().min(len - 1);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(s.as_ptr(), buf.cast::<u8>(), n);
            *buf.add(n) = 0;
        }
    }
    s.len()
}

/// The C string at `p` as a path; `None` for null or text that is not UTF-8.
///
/// # Safety
/// `p` is null or a NUL-terminated string.
unsafe fn path_arg<'a>(p: *const std::ffi::c_char) -> Option<&'a Path> {
    if p.is_null() {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(p) }
        .to_str()
        .ok()
        .map(Path::new)
}

/// Whether the song has changes that are not saved.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_is_modified(app: *const OrbApp) -> bool {
    unsafe { &*app }.is_modified()
}

/// Whether the song has a file (false for a new song).
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_has_file(app: *const OrbApp) -> bool {
    unsafe { &*app }.song_path().is_some()
}

/// The song's name (its file's name, or "Untitled") into `buf` of `len` bytes, UTF-8 and
/// NUL-terminated; returns its full length in bytes.
///
/// # Safety
/// `app` is live; `buf` holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_song_name(
    app: *const OrbApp,
    buf: *mut std::ffi::c_char,
    len: usize,
) -> usize {
    unsafe { copy_out(&(*app).song_name(), buf, len) }
}

/// The song's file (UTF-8, NUL-terminated) into `buf` of `len` bytes, empty for a song with no
/// file; returns its full length in bytes.
///
/// # Safety
/// `app` is live; `buf` holds `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_song_path(
    app: *const OrbApp,
    buf: *mut std::ffi::c_char,
    len: usize,
) -> usize {
    let app = unsafe { &*app };
    let path = app
        .song_path()
        .map(|p| p.to_string_lossy())
        .unwrap_or_default();
    unsafe { copy_out(&path, buf, len) }
}

/// Save: writes the song to its file. False with nothing written for a song with no file, or
/// when the write fails (the panel's message box says why).
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_save(app: *mut OrbApp) -> bool {
    unsafe { &mut *app }.save()
}

/// Writes the song to `path` (UTF-8, NUL-terminated); the song then belongs to that file and has
/// no unsaved changes. False when the write fails (the panel's message box says why).
///
/// # Safety
/// `app` is live; `path` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_save_to(app: *mut OrbApp, path: *const std::ffi::c_char) -> bool {
    match unsafe { path_arg(path) } {
        Some(p) => unsafe { &mut *app }.save_to(p),
        None => false,
    }
}

/// Replaces the song with the one the app starts with (no question: the app asks first).
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_new_song(app: *mut OrbApp) {
    unsafe { &mut *app }.new_song();
}

/// Writes the song as Save would to `path` (UTF-8, NUL-terminated) without changing it: it
/// keeps its file and its unsaved changes. False when the write fails.
///
/// # Safety
/// `app` is live; `path` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_write_copy(
    app: *mut OrbApp,
    path: *const std::ffi::c_char,
) -> bool {
    match unsafe { path_arg(path) } {
        Some(p) => unsafe { &mut *app }.write_copy(p),
        None => false,
    }
}

/// Opens the copy at `copy` as the song with unsaved changes whose file is `original` (NULL for
/// none). False when the copy cannot be opened: the song stays and the message box says why.
///
/// # Safety
/// `app` is live; `copy` is a NUL-terminated string; `original` is null or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_restore(
    app: *mut OrbApp,
    copy: *const std::ffi::c_char,
    original: *const std::ffi::c_char,
) -> bool {
    match unsafe { path_arg(copy) } {
        Some(c) => unsafe { &mut *app }.restore(c, unsafe { path_arg(original) }),
        None => false,
    }
}

/// Plays the mod file at `path` (UTF-8, NUL-terminated); an error (not recrypted, not a mod)
/// shows in the panel's message box and the kit stays as it was.
///
/// # Safety
/// `app` is live; `path` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_open_mod(app: *mut OrbApp, path: *const std::ffi::c_char) {
    let app = unsafe { &mut *app };
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    if let Ok(p) = path.to_str() {
        app.open_mod(Path::new(p));
    }
}

/// Shows `message` (UTF-8, NUL-terminated) in the panel's message box: what the app could not
/// do outside the panel (a file that could not be brought into the library).
///
/// # Safety
/// `app` is live; `message` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_report(app: *mut OrbApp, message: *const std::ffi::c_char) {
    let app = unsafe { &mut *app };
    let m = unsafe { std::ffi::CStr::from_ptr(message) };
    app.ui.fail(m.to_string_lossy().into_owned());
}

/// Sets the folder (UTF-8, NUL-terminated) where a song's mod is looked up by its name.
///
/// # Safety
/// `app` is live; `path` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_set_mods_dir(app: *mut OrbApp, path: *const std::ffi::c_char) {
    let app = unsafe { &mut *app };
    let path = unsafe { std::ffi::CStr::from_ptr(path) };
    if let Ok(p) = path.to_str() {
        app.set_mods_dir(Path::new(p));
    }
}

/// Play.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_play(app: *mut OrbApp) {
    unsafe { &mut *app }.send(Command::Play);
}

/// Stop (and locate to the start of the bar).
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_stop(app: *mut OrbApp) {
    unsafe { &mut *app }.send(Command::Stop);
}

/// Call on the main thread about once a frame: frees what the audio thread handed back.
/// Returns whether the song plays.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_tick(app: *mut OrbApp) -> bool {
    unsafe { &mut *app }.tick()
}

/// Render calls that went silent because the resampler failed.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_output_errors(app: *mut OrbApp) -> u64 {
    unsafe { &mut *app }.output_errors()
}

/// A touch from the app's view: `phase` is `ORB_TOUCH_BEGAN` (0), `MOVED` (1), `ENDED` (2) or
/// `CANCELLED` (3); `id` is the same from a touch's start to its end; `x` and `y` are in
/// points from the view's top left. Other phases are ignored.
///
/// # Safety
/// `app` is live; called on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_touch(app: *mut OrbApp, id: u64, phase: u32, x: f32, y: f32) {
    if let Some(phase) = touch::phase(phase) {
        unsafe { &mut *app }.touch(id, phase, egui::Pos2::new(x, y));
    }
}

/// The frames the engine has rendered (44.1 kHz), from the player's snapshot.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_frames(app: *mut OrbApp) -> u64 {
    unsafe { &mut *app }.frames()
}

/// Render calls that took longer than the audio they produced.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_overruns(app: *const OrbApp) -> u64 {
    unsafe { &*app }.overruns()
}

/// The audio half for a device at `sample_rate` Hz, once; null after the first call or for a
/// rate the resampler refuses. Free it with [`orb_audio_free`] after the audio unit stopped.
///
/// # Safety
/// `app` is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_app_take_audio(app: *mut OrbApp, sample_rate: u32) -> *mut OrbAudio {
    match unsafe { &mut *app }.take_audio(sample_rate) {
        Some(a) => Box::into_raw(Box::new(a)),
        None => std::ptr::null_mut(),
    }
}

/// The render block's body: fills `frames` frames of `left` and `right`. No lock, no
/// allocation.
///
/// # Safety
/// `audio` is live and used by one thread at a time; `left` and `right` hold `frames` floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_audio_render(
    audio: *mut OrbAudio,
    left: *mut f32,
    right: *mut f32,
    frames: u32,
) {
    let audio = unsafe { &mut *audio };
    let n = frames as usize;
    let (l, r) = unsafe {
        (
            std::slice::from_raw_parts_mut(left, n),
            std::slice::from_raw_parts_mut(right, n),
        )
    };
    audio.render(l, r);
}

/// Frees an [`OrbAudio`]. Null is ignored.
///
/// # Safety
/// `audio` is null or from [`orb_app_take_audio`], not freed yet, and no longer rendering.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn orb_audio_free(audio: *mut OrbAudio) {
    if !audio.is_null() {
        drop(unsafe { Box::from_raw(audio) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orb_player::Player;

    fn interleave(l: &[f32], r: &[f32]) -> Vec<f32> {
        l.iter().zip(r).flat_map(|(a, b)| [*a, *b]).collect()
    }

    /// The render body at 44.1 kHz equals `Audio::render_f32` called directly on an identical
    /// player, for render sizes that do not line up with the engine's calls or the inner step.
    #[test]
    fn render_equals_render_f32() {
        let bytes = std::fs::read(song_path()).unwrap();
        let song = orb_ui::session::open_bytes(&bytes, "test").unwrap().engine;
        let samples = rbm::standard::builtin_samples();
        let mut players = [0, 1].map(|_| {
            let (mut p, a) = Player::new(Arc::new(Tables::new()), Some(samples.clone()));
            assert!(p.load(&song, Some(samples.clone())).is_ok());
            assert!(p.send(Command::Play).is_ok());
            (p, a)
        });
        let [(_, a), (_, direct)] = &mut players;
        let mut audio = OrbAudio::new(
            std::mem::replace(a, Player::new(Arc::new(Tables::new()), None).1),
            RATE,
            Arc::default(),
        )
        .unwrap();

        let mut nonzero = false;
        for &n in [1usize, 441, 1000, 4096, 7, 2048, 513, 512]
            .iter()
            .cycle()
            .take(64)
        {
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            audio.render(&mut l, &mut r);
            let mut want = vec![0.0; 2 * n];
            direct.render_f32(&mut want);
            assert_eq!(interleave(&l, &r), want);
            nonzero |= want.iter().any(|&x| x != 0.0);
        }
        assert!(nonzero, "the song is silent");
    }

    /// The app starts on the template song, which Play makes heard with no song file (spec: "No song file is needed").
    #[test]
    fn new_song_is_audible() {
        let mut a = OrbApp::new();
        a.send(Command::Play);
        let mut audio = a.take_audio(RATE).unwrap();
        let (mut l, mut r) = (vec![0.0; 44_100], vec![0.0; 44_100]);
        audio.render(&mut l, &mut r);
        assert!(
            l.iter().chain(&r).any(|&x| x != 0.0),
            "the new song is silent"
        );
        assert!(a.tick());
    }

    /// The C functions round-trip: make, open a song file, play, take the audio at 48 kHz,
    /// render, draw nothing, free.
    #[test]
    fn c_interface_round_trip() {
        let path = std::ffi::CString::new(song_path().to_str().unwrap()).unwrap();
        unsafe {
            let app = orb_app_new();
            orb_app_open_song(app, path.as_ptr());
            orb_app_play(app);
            let audio = orb_app_take_audio(app, 48_000);
            assert!(!audio.is_null());
            assert!(orb_app_take_audio(app, 48_000).is_null());
            let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
            for _ in 0..20 {
                orb_audio_render(audio, l.as_mut_ptr(), r.as_mut_ptr(), 4800);
            }
            assert!(l.iter().chain(&r).any(|&x| x != 0.0));
            assert!(orb_app_tick(app));
            assert!(orb_app_frames(app) > 0);
            assert_eq!(orb_app_output_errors(app), 0);
            let _ = orb_app_overruns(app);
            orb_app_stop(app);
            orb_audio_free(audio);
            orb_app_free(app);
        }
    }

    /// A control's center (the modern skin), in points of a 1:1 screen.
    fn center(id: &str) -> egui::Pos2 {
        let c = orb_ui::layout::controls()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap();
        egui::Pos2::new(c.x + c.w / 2.0, c.y + c.h / 2.0)
    }

    const SIZE: egui::Vec2 = egui::vec2(orb_ui::layout::PANEL_W, orb_ui::layout::PANEL_H);

    /// Touches sent through `orb_app_touch` reach the panel's touch path with their ids:
    /// begin grabs, move drags, end releases, cancel puts back and releases.
    #[test]
    fn touches_reach_the_panel_with_their_ids() {
        let (cutoff, reso) = ("tb303_1.cutoff", "tb303_1.reso");
        let ctx = egui::Context::default();
        let app = orb_app_new();
        let a = unsafe { &mut *app };
        let mut t = 0.0;
        let mut pass = |a: &mut OrbApp| {
            t += 0.016;
            a.run_pass(&ctx, SIZE, t).textures_delta.clear();
        };
        pass(a);
        a.ui.panel.set_knob(cutoff, 0);
        a.ui.panel.set_knob(reso, 0);
        let (pc, pr) = (center(cutoff), center(reso));
        unsafe {
            orb_app_touch(app, 11, 0, pc.x, pc.y);
            orb_app_touch(app, 22, 0, pr.x, pr.y);
            // an unknown phase is ignored
            orb_app_touch(app, 33, 9, pc.x, pc.y);
        }
        pass(a);
        assert_eq!(a.ui.panel.touch_held, [cutoff, reso]);
        unsafe { orb_app_touch(app, 11, 1, pc.x, pc.y - 31.0) };
        pass(a);
        assert_eq!(a.ui.panel.knob(cutoff), 500);
        assert_eq!(a.ui.panel.knob(reso), 0);
        unsafe { orb_app_touch(app, 11, 2, pc.x, pc.y - 31.0) };
        pass(a);
        assert_eq!(a.ui.panel.touch_held, [reso]);
        unsafe { orb_app_touch(app, 22, 1, pr.x, pr.y - 31.0) };
        pass(a);
        assert_eq!(a.ui.panel.knob(reso), 500);
        unsafe { orb_app_touch(app, 22, 3, pr.x, pr.y - 31.0) };
        pass(a);
        assert_eq!(a.ui.panel.knob(reso), 0, "a cancel puts the knob back");
        assert_eq!(a.ui.panel.knob(cutoff), 500);
        assert!(a.ui.panel.touch_held.is_empty());
        unsafe { orb_app_free(app) };
    }

    /// The error box (a modal over the whole panel, which the panel's touch path does not
    /// reach) takes the first finger as the pointer, so that it can be pressed; a second finger
    /// meanwhile stays a touch. With the box closed, touches stay touches (the test above).
    #[test]
    fn a_touch_on_a_window_drives_the_pointer() {
        let ctx = egui::Context::default();
        let mut a = OrbApp::new();
        a.open_song(Path::new("/nonexistent/song.rbs"));
        for k in 0..3 {
            a.run_pass(&ctx, SIZE, k as f64 * 0.016)
                .textures_delta
                .clear();
        }
        let panel = a.panel_layer;
        let p = center("tb303_1.cutoff");
        assert!(
            ctx.layer_id_at(p).is_some_and(|l| Some(l) != panel),
            "the error box's backdrop covers the panel"
        );
        a.touch(1, egui::TouchPhase::Start, p);
        a.touch(2, egui::TouchPhase::Start, p);
        a.touch(1, egui::TouchPhase::End, p);
        let events = a.touches.take_events(|p| ctx.layer_id_at(p), panel);
        assert!(matches!(
            events[..],
            [
                egui::Event::PointerMoved(_),
                egui::Event::PointerButton { pressed: true, .. },
                egui::Event::Touch {
                    id: egui::TouchId(2),
                    ..
                },
                egui::Event::PointerButton { pressed: false, .. },
                egui::Event::PointerGone,
            ]
        ));
    }

    /// The built-in kit repacked as a recrypted mod called `name`, written to `dir`.
    fn mod_named(dir: &Path, name: &str) -> std::path::PathBuf {
        let r = rbm::Rbm::parse(rbm::standard::EMBEDDED.to_vec()).unwrap();
        let t = rbm::KeyTable::embedded(&r).unwrap();
        let mut u = rbm::pack::unpack(&r, &t).unwrap();
        u.manifest.info.name = name.into();
        let path = dir.join(format!("{name}.rbm"));
        std::fs::write(&path, rbm::pack::pack(&u.manifest, &u.files).unwrap()).unwrap();
        path
    }

    /// The shipped song with its GLOB naming `mod_name`, written to `dir`.
    fn song_naming(dir: &Path, mod_name: &str) -> std::path::PathBuf {
        let mut s = rbs::Song::parse(&std::fs::read(song_path()).unwrap()).unwrap();
        s.glob.mod_name = mod_name.into();
        let path = dir.join("song.rbs");
        std::fs::write(&path, s.write().unwrap()).unwrap();
        path
    }

    fn c(p: &Path) -> std::ffi::CString {
        std::ffi::CString::new(p.to_str().unwrap()).unwrap()
    }

    /// A recrypted mod opened through the C interface becomes the kit; one that is not
    /// recrypted, and a file that is no mod, leave the kit and say why.
    #[test]
    fn a_mod_opens_and_a_raw_one_says_to_recrypt() {
        use orb_cli::mods::Kit;
        let d = tempfile::tempdir().unwrap();
        let good = mod_named(d.path(), "Test Kit");
        // an empty CAT of type PRBM parses but has no key window: not recrypted
        let raw = d.path().join("OLD.RBM");
        std::fs::write(
            &raw,
            [b"CAT ".as_slice(), &4u32.to_be_bytes(), b"PRBM"].concat(),
        )
        .unwrap();
        let junk = d.path().join("junk.rbm");
        std::fs::write(&junk, b"hello").unwrap();

        let app = orb_app_new();
        let a = unsafe { &mut *app };
        unsafe { orb_app_open_mod(app, c(&good).as_ptr()) };
        assert_eq!(a.ui.doc.kit, Kit::Mod(good.clone()));
        assert_eq!(a.ui.doc.mod_name, "Test Kit");
        assert!(a.ui.errors.is_empty(), "{:?}", a.ui.errors);

        unsafe { orb_app_open_mod(app, c(&raw).as_ptr()) };
        assert_eq!(a.ui.doc.kit, Kit::Mod(good.clone()), "the kit stays");
        let e = a.ui.errors.pop_front().unwrap();
        assert!(
            e.contains("OLD.RBM") && e.contains("orb mod recrypt"),
            "{e}"
        );

        let m = std::ffi::CString::new("x.rbs could not be added").unwrap();
        unsafe { orb_app_report(app, m.as_ptr()) };
        assert_eq!(a.ui.errors.pop_front().unwrap(), "x.rbs could not be added");

        unsafe { orb_app_open_mod(app, c(&junk).as_ptr()) };
        assert_eq!(a.ui.doc.kit, Kit::Mod(good));
        let e = a.ui.errors.pop_front().unwrap();
        assert!(e.contains("junk.rbm: not a mod"), "{e}");
        unsafe { orb_app_free(app) };
    }

    /// With the mods folder set, a song opens with the mod it names; a song naming a mod that
    /// is not there plays the built-in kit and the message names the mod.
    #[test]
    fn a_song_opens_with_its_mod_from_the_mods_folder() {
        use orb_cli::mods::Kit;
        let d = tempfile::tempdir().unwrap();
        let mods = d.path().join("Mods");
        std::fs::create_dir(&mods).unwrap();
        let kit = mod_named(&mods, "Test Kit");
        let songs = d.path().join("Songs");
        std::fs::create_dir(&songs).unwrap();

        let app = orb_app_new();
        let a = unsafe { &mut *app };
        unsafe { orb_app_set_mods_dir(app, c(&mods).as_ptr()) };
        unsafe { orb_app_open_song(app, c(&song_naming(&songs, "Test Kit")).as_ptr()) };
        assert_eq!(a.ui.doc.kit, Kit::Mod(kit));
        assert!(a.ui.errors.is_empty(), "{:?}", a.ui.errors);

        // unsaved changes do not stop the next song here: the app asks before it calls
        a.ui.doc.modified = true;
        unsafe { orb_app_open_song(app, c(&song_naming(&songs, "Elsewhere")).as_ptr()) };
        assert!(!a.ui.doc.modified, "the new song replaced the changed one");
        assert_eq!(a.ui.doc.kit, Kit::Standard);
        let e = a.ui.errors.pop_front().unwrap();
        assert!(
            e.contains("\"Elsewhere\"") && e.contains("library's Mods"),
            "{e}"
        );

        // a file that is no song: named by its file name, the song stays
        let bad = songs.join("bad.rbs");
        std::fs::write(&bad, b"not a song").unwrap();
        let open = a.ui.doc.path.clone();
        assert!(open.is_some());
        unsafe { orb_app_open_song(app, c(&bad).as_ptr()) };
        let e = a.ui.errors.pop_front().unwrap();
        assert!(e.starts_with("bad.rbs: not a valid .rbs song"), "{e}");
        assert_eq!(a.ui.doc.path, open, "the song that was open stays");
        unsafe { orb_app_free(app) };
    }

    /// Turns the 303's cutoff by a touch drag through the panel, as a finger does; returns
    /// its new value as a song file holds it.
    fn turn_a_knob(a: &mut OrbApp) -> i32 {
        let id = "tb303_1.cutoff";
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut pass = |a: &mut OrbApp| {
            t += 0.016;
            a.run_pass(&ctx, SIZE, t).textures_delta.clear();
        };
        pass(a);
        let before = a.ui.panel.knob(id);
        let p = center(id);
        let dy = if before > 500 { 31.0 } else { -31.0 };
        a.touch(7, egui::TouchPhase::Start, p);
        pass(a);
        a.touch(7, egui::TouchPhase::Move, p + egui::vec2(0.0, dy));
        pass(a);
        a.touch(7, egui::TouchPhase::End, p + egui::vec2(0.0, dy));
        pass(a);
        pass(a);
        let after = a.ui.panel.knob(id);
        let send = orb_ui::behavior::knob_send;
        assert_ne!(send(after), send(before), "the drag turned the knob");
        send(after)
    }

    /// The cutoff's value as a song file holds it (0 to 127).
    fn cutoff(a: *const OrbApp) -> i32 {
        orb_ui::behavior::knob_send(unsafe { &*a }.ui.panel.knob("tb303_1.cutoff"))
    }

    /// The shipped song copied into `dir` under `name`.
    fn song_copy(dir: &Path, name: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::copy(song_path(), &p).unwrap();
        p
    }

    fn name_of(app: *const OrbApp) -> String {
        let mut buf = [0 as std::ffi::c_char; 256];
        let n = unsafe { orb_app_song_name(app, buf.as_mut_ptr(), buf.len()) };
        let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
        assert_eq!(n, s.to_bytes().len());
        s.to_str().unwrap().to_owned()
    }

    /// A song opened is not modified and has its file's name; a knob turned on the panel makes
    /// it modified; a new song is Untitled with no file.
    #[test]
    fn the_songs_state() {
        let d = tempfile::tempdir().unwrap();
        let song = song_copy(d.path(), "Haste.rbs");
        let app = orb_app_new();
        let a = unsafe { &mut *app };
        unsafe {
            assert!(!orb_app_is_modified(app));
            assert!(!orb_app_has_file(app));
            assert_eq!(name_of(app), "Untitled");
            assert_eq!(orb_app_song_path(app, std::ptr::null_mut(), 0), 0);

            orb_app_open_song(app, c(&song).as_ptr());
            assert!(!orb_app_is_modified(app));
            assert!(orb_app_has_file(app));
            assert_eq!(name_of(app), "Haste.rbs");
            let mut buf = [0 as std::ffi::c_char; 1024];
            let n = orb_app_song_path(app, buf.as_mut_ptr(), buf.len());
            let p = std::ffi::CStr::from_ptr(buf.as_ptr()).to_str().unwrap();
            assert_eq!(
                (n, Path::new(p)),
                (song.to_str().unwrap().len(), song.as_path())
            );
            // a buffer too small: cut, NUL-terminated, the full length returned
            let mut small = [1 as std::ffi::c_char; 4];
            assert_eq!(orb_app_song_name(app, small.as_mut_ptr(), 4), 9);
            assert_eq!(std::ffi::CStr::from_ptr(small.as_ptr()).to_bytes(), b"Has");
        }
        turn_a_knob(a);
        assert!(unsafe { orb_app_is_modified(app) });
        unsafe { orb_app_free(app) };
    }

    /// A changed song saved to another file opens again with the change and its mod name; it
    /// then belongs to that file and is not modified; Save with no file writes nothing; a write
    /// into a missing folder fails with a message naming the file, not the folder.
    #[test]
    fn save_and_save_to() {
        let d = tempfile::tempdir().unwrap();
        let original = song_copy(d.path(), "Haste.rbs");
        let original_bytes = std::fs::read(&original).unwrap();
        let app = orb_app_new();
        let a = unsafe { &mut *app };
        unsafe { orb_app_open_song(app, c(&original).as_ptr()) };
        let mod_name = a.ui.doc.mod_name.clone();
        let turned = turn_a_knob(a);

        let out = d.path().join("Night Ride.rbs");
        assert!(unsafe { orb_app_save_to(app, c(&out).as_ptr()) });
        assert_eq!(a.ui.doc.path.as_deref(), Some(out.as_path()));
        assert!(!a.is_modified());
        assert_eq!(a.ui.status.as_deref(), Some("Saved Night Ride.rbs"));
        assert!(a.ui.errors.is_empty(), "{:?}", a.ui.errors);
        assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
        assert!(rbs::Song::parse(&std::fs::read(&out).unwrap()).is_ok());

        let b = orb_app_new();
        unsafe { orb_app_open_song(b, c(&out).as_ptr()) };
        let bb = unsafe { &mut *b };
        assert_eq!(cutoff(b), turned);
        assert_eq!(bb.ui.doc.mod_name, mod_name);
        assert!(bb.ui.errors.is_empty(), "{:?}", bb.ui.errors);
        unsafe { orb_app_free(b) };

        // Save to the song's own file
        let turned = turn_a_knob(a);
        assert!(unsafe { orb_app_save(app) });
        assert!(!a.is_modified());
        let b = orb_app_new();
        unsafe { orb_app_open_song(b, c(&out).as_ptr()) };
        assert_eq!(cutoff(b), turned);
        unsafe { orb_app_free(b) };

        // a write that fails: the file's name only, the song keeps its changes and its file
        turn_a_knob(a);
        let missing = d.path().join("Missing").join("x.rbs");
        assert!(!unsafe { orb_app_save_to(app, c(&missing).as_ptr()) });
        let e = a.ui.errors.pop_front().unwrap();
        assert!(e.starts_with("x.rbs: cannot write"), "{e}");
        assert!(!e.contains(d.path().to_str().unwrap()), "{e}");
        assert!(a.is_modified());
        assert_eq!(a.ui.doc.path.as_deref(), Some(out.as_path()));
        unsafe { orb_app_free(app) };

        // Save with no file: false, nothing written
        let app = orb_app_new();
        turn_a_knob(unsafe { &mut *app });
        let listed = || std::fs::read_dir(d.path()).unwrap().count();
        let files = listed();
        assert!(!unsafe { orb_app_save(app) });
        assert_eq!(listed(), files);
        assert!(unsafe { orb_app_is_modified(app) });
        assert!(unsafe { &*app }.ui.errors.is_empty());
        unsafe { orb_app_free(app) };
    }

    /// New gives the song the app starts with: the same bytes as a new app's song, the
    /// built-in kit, Untitled, not modified; Play makes it heard.
    #[test]
    fn new_song_is_the_starting_song() {
        use orb_cli::mods::Kit;
        let mut fresh = OrbApp::new();
        let want = fresh.ui.song_bytes().unwrap();

        let d = tempfile::tempdir().unwrap();
        let mods = d.path().join("Mods");
        std::fs::create_dir(&mods).unwrap();
        mod_named(&mods, "Test Kit");
        let mut a = OrbApp::new();
        a.set_mods_dir(&mods);
        a.open_song(&song_naming(d.path(), "Test Kit"));
        assert!(matches!(a.ui.doc.kit, Kit::Mod(_)));
        turn_a_knob(&mut a);

        let app: *mut OrbApp = &mut a;
        unsafe { orb_app_new_song(app) };
        assert_eq!(a.ui.song_bytes().unwrap(), want);
        assert_eq!(a.ui.doc.kit, Kit::Standard);
        assert_eq!(a.song_name(), "Untitled");
        assert!(a.song_path().is_none());
        assert!(!a.is_modified());

        a.send(Command::Play);
        let mut audio = a.take_audio(RATE).unwrap();
        let (mut l, mut r) = (vec![0.0; 44_100], vec![0.0; 44_100]);
        audio.render(&mut l, &mut r);
        assert!(
            l.iter().chain(&r).any(|&x| x != 0.0),
            "the new song is silent"
        );
    }

    /// A copy of a changed song, restored with its original's path, has the change, is
    /// modified and belongs to the original, whose file is unchanged; a copy that cannot be read
    /// leaves the song and says so in the original's name.
    #[test]
    fn write_copy_and_restore() {
        let d = tempfile::tempdir().unwrap();
        let original = song_copy(d.path(), "Haste.rbs");
        let original_bytes = std::fs::read(&original).unwrap();
        let recovery = d.path().join(".Recovery");
        std::fs::create_dir(&recovery).unwrap();
        let copy = recovery.join("song.rbs");

        let app = orb_app_new();
        let a = unsafe { &mut *app };
        unsafe { orb_app_open_song(app, c(&original).as_ptr()) };
        let turned = turn_a_knob(a);
        assert!(unsafe { orb_app_write_copy(app, c(&copy).as_ptr()) });
        assert!(a.is_modified(), "the copy leaves the song changed");
        assert_eq!(a.song_path(), Some(original.as_path()));
        assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
        unsafe { orb_app_free(app) };

        let app = orb_app_new();
        let a = unsafe { &mut *app };
        assert!(unsafe { orb_app_restore(app, c(&copy).as_ptr(), c(&original).as_ptr()) });
        assert!(a.is_modified());
        assert_eq!(a.song_path(), Some(original.as_path()));
        assert_eq!(a.song_name(), "Haste.rbs");
        assert_eq!(cutoff(app), turned);
        assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
        assert!(a.ui.errors.is_empty(), "{:?}", a.ui.errors);
        // saved: the original's file holds the change
        assert!(a.save());
        let b = orb_app_new();
        unsafe { orb_app_open_song(b, c(&original).as_ptr()) };
        assert_eq!(cutoff(b), turned);
        unsafe { orb_app_free(b) };

        // restored with no file: Untitled, modified
        assert!(unsafe { orb_app_restore(app, c(&copy).as_ptr(), std::ptr::null()) });
        assert!(a.is_modified() && a.song_path().is_none());
        assert_eq!(a.song_name(), "Untitled");

        // a copy that is no song: false, the song stays, the message names the original
        std::fs::write(&copy, b"not a song").unwrap();
        a.open_song(&original);
        assert!(!unsafe { orb_app_restore(app, c(&copy).as_ptr(), c(&original).as_ptr()) });
        assert_eq!(a.song_path(), Some(original.as_path()));
        assert!(!a.is_modified());
        let e = a.ui.errors.pop_front().unwrap();
        assert!(e.starts_with("The unsaved changes to Haste.rbs:"), "{e}");
        assert!(!e.contains(".Recovery"), "{e}");
        unsafe { orb_app_free(app) };
    }

    /// Saving while the song plays, on the main thread while the audio thread renders in
    /// device-sized calls, makes no overrun: a second before the saves and a second after.
    #[test]
    fn saving_while_playing_keeps_overruns_at_zero() {
        use std::sync::atomic::AtomicBool;
        let d = tempfile::tempdir().unwrap();
        let mut a = OrbApp::new();
        a.open_song(&song_copy(d.path(), "Haste.rbs"));
        a.send(Command::Play);
        let mut audio = a.take_audio(RATE).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        let render = std::thread::spawn(move || {
            let (mut l, mut r) = ([0.0; 512], [0.0; 512]);
            while !stop.load(Ordering::Relaxed) {
                audio.render(&mut l, &mut r);
                // paced as a device asks: about one call per 512 frames' time
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
        let wait_for = |a: &mut OrbApp, frames: u64| {
            while a.frames() < frames {
                a.tick();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        wait_for(&mut a, 44_100);
        let start = a.frames();
        for k in 0..5 {
            turn_a_knob(&mut a);
            assert!(a.save_to(&d.path().join(format!("saved {k}.rbs"))));
            assert!(a.write_copy(&d.path().join("copy.rbs")));
        }
        wait_for(&mut a, start + 44_100);
        done.store(true, Ordering::Relaxed);
        render.join().unwrap();
        assert!(a.tick(), "the song still plays");
        assert_eq!(a.overruns(), 0);
        assert!(a.ui.errors.is_empty(), "{:?}", a.ui.errors);
    }

    /// A shipped song of the corpus that uses the built-in kit.
    fn song_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/songs/shipped/A Taste of Haste.rbs")
    }
}
