//! The web page (task-172, `docs/web.md` section 7): the standalone app's window as a page,
//! built for wasm32 by `scripts/build-web.sh` (the module `crates/orb-web` calls [`start`]).
//!
//! What the browser gives the page instead of the desktop's:
//! - **Files.** The page sees no folders of the computer. The songs and mods it reads are those the
//!   user picked ([`pick`]: File > Open..., the Mods menu's Choose File... and Choose Mods
//!   Folder...) or dropped onto the page ([`App::web_dropped`]), held in memory for the session
//!   (`orb_cli::fs`: [`SONGS_DIR`] for songs and single mods, [`MODS_DIR`] for the picked mods
//!   folder). The rb-songs and rb-mods collections are files of the memory file system too
//!   ([`crate::collection`]: `/rb-songs/...`, `/rb-mods/...`), listed from the page's `index.json`
//!   and downloaded when used ([`App::web_load_then`], task-174). Save As and Export ask the
//!   browser where to write ([`pick_save`]: its own save picker, `showSaveFilePicker`, where it has
//!   one, else a download named after the song); there is no in-app save dialog on the web.
//! - **Settings** in `localStorage`, under the key `/OpenRB-338/OpenRB-338.toml`, the same TOML
//!   text as the native file (`settings.rs`, task-170).
//! - **Audio** in an AudioWorklet ([`orb_player::web::WebOutput`] and
//!   [`orb_player::remote::Player`], docs/web.md sections 1 to 6), at 44100 Hz.
//! - **A panic** logs to the console (eframe's handler, then [`install_panic_hook`]'s line) and
//!   shows the page's error box (the `#orb-error` element of `web/index.html`); the module is dead
//!   after it (wasm32 aborts), so the box offers a reload.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// The folder of the songs and single mods picked or dropped, and of the saves.
pub const SONGS_DIR: &str = "/Songs";
/// The folder under which a picked mods folder is kept (`/Mods/<its name>`).
pub const MODS_DIR: &str = "/Mods";

fn window() -> Option<web_sys::Window> {
    web_sys::window()
}

fn document() -> Option<web_sys::Document> {
    window()?.document()
}

fn js_text(e: JsValue) -> String {
    e.as_string()
        .or_else(|| {
            e.dyn_ref::<js_sys::Error>()
                .map(|e| String::from(e.message()))
        })
        .unwrap_or_else(|| format!("{e:?}"))
}

// ---- localStorage ----------------------------------------------------------------------------

/// The value of `key` in the page's `localStorage` (none: no such key, or no storage).
pub fn storage_get(key: &str) -> Option<String> {
    window()?.local_storage().ok()??.get_item(key).ok()?
}

/// Sets `key` in the page's `localStorage`.
pub fn storage_set(key: &str, value: &str) -> Result<(), String> {
    let s = window()
        .and_then(|w| w.local_storage().ok().flatten())
        .ok_or("this browser gives the page no localStorage")?;
    s.set_item(key, value).map_err(js_text)
}

/// Removes `key` from the page's `localStorage` (nothing without storage).
pub fn storage_remove(key: &str) {
    if let Some(s) = window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = s.remove_item(key);
    }
}

// ---- downloads -------------------------------------------------------------------------------

/// Has the browser download `bytes` as the file `name` (a Blob URL on a link that is clicked).
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    let doc = document().ok_or("no document")?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type("application/octet-stream");
    let blob =
        web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag).map_err(js_text)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js_text)?;
    let a: web_sys::HtmlAnchorElement = doc
        .create_element("a")
        .map_err(js_text)?
        .dyn_into()
        .map_err(|_| "not an anchor")?;
    a.set_href(&url);
    a.set_download(name);
    a.style().set_property("display", "none").map_err(js_text)?;
    let body = doc.body().ok_or("no body")?;
    body.append_child(&a).map_err(js_text)?;
    a.click();
    let _ = body.remove_child(&a);
    // the download has started from the URL; it is freed a while later
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    if let Some(w) = window() {
        let _ =
            w.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60_000);
    }
    Ok(())
}

// ---- the page's title and the unload question ------------------------------------------------

/// Sets the page's title (eframe's web runner does not apply `ViewportCommand::Title`).
pub fn set_title(title: &str) {
    if let Some(d) = document() {
        d.set_title(title);
    }
}

/// Whether the browser asks before the page is closed or reloaded: while the song has unsaved
/// changes (the native window's close prompt; a page can only ask the browser's own question).
pub fn set_unsaved(unsaved: bool) {
    thread_local! {
        static SET: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
    if SET.replace(Some(unsaved)) == Some(unsaved) {
        return;
    }
    let Some(w) = window() else {
        return;
    };
    if unsaved {
        let f = Closure::<dyn Fn(web_sys::Event)>::new(|e: web_sys::Event| e.prevent_default());
        w.set_onbeforeunload(Some(f.as_ref().unchecked_ref()));
        f.forget();
    } else {
        w.set_onbeforeunload(None);
    }
}

// ---- Options > Radio Mode (task-338) ---------------------------------------------------------

/// How long a pick may take (the prompt, the downloads) before radio mode gives up on it and
/// looks for the next loop end, in milliseconds.
const RADIO_PICK_MS: f64 = 60_000.0;

/// Options > Radio Mode of the page (task-338, `docs/web.md` section 9.5): keeps opening and
/// playing random songs of the collection, one at each loop end. Not kept between loads.
#[derive(Default)]
pub struct Radio {
    /// The menu item's check.
    pub(crate) on: bool,
    /// The turn-on's open waits for the unsaved-changes prompt of this document: a Cancel turns
    /// radio mode off again.
    arming: Option<u64>,
    /// A random song was asked for while this document was open, at this time (`Date.now()`):
    /// no other is asked for until the document changes or the time runs out.
    picked: Option<(u64, f64)>,
    /// The document number last seen.
    seen: u64,
    /// The song opened by radio mode is to be played as soon as its player is ready.
    play_due: bool,
    /// Radio mode was started by a link: until the audio runs (the first tap), the status line
    /// says to tap.
    hint: bool,
    /// The last frame's player generation and its count of loop ends the player stopped at
    /// (`Snapshot::loop_ends`, task-347): a rise within a generation is the end of the song.
    ends: Option<(u32, u32)>,
    /// The random song picked ahead and being downloaded into the cache and the memory file
    /// system ([`PREFETCH`]), opened at the loop end or by the skip button (task-347).
    next: Option<PathBuf>,
    /// The document number a pick ahead was last tried for: one try per document.
    prefetch_for: u64,
    /// The song picked ahead, sent to the player as its waiting song once downloaded
    /// (task-354): the player starts it by itself at the loop end, and the page then makes it
    /// the open document (`App::web_radio_started`).
    queued: Option<Queued>,
    /// The last waiting song's id.
    queued_id: u32,
    /// The document number a waiting song was last tried for: one try per document.
    queue_for: u64,
}

/// A waiting song sent to the player (task-354).
struct Queued {
    id: u32,
    /// The document number it waits behind: another document drops it.
    behind: u64,
    path: PathBuf,
    opened: crate::session::Opened,
    mod_name: String,
    kit: orb_cli::mods::Kit,
}

/// How far the download of the song picked ahead is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ahead {
    Running,
    Done,
    Failed,
}

thread_local! {
    /// The song radio mode picked ahead (task-347) and how its download went.
    static PREFETCH: RefCell<Option<(PathBuf, Ahead)>> = const { RefCell::new(None) };
}

// ---- the address bar and the History API (task-326) ------------------------------------------

/// What the page's links need of the app (`App::web_nav_frame`).
#[derive(Default)]
pub struct WebNav {
    /// The document number the address was last made for.
    pub(crate) seen: u64,
    /// The link of the open document: a collection song (with the collection mod it plays when
    /// that is not the one it resolves to), a collection mod's demo song, or none.
    pub(crate) doc_link: Option<crate::collection::Link>,
    /// The collection mod whose demo song was just opened (`App::open_demo_inner`).
    pub(crate) demo_of: Option<PathBuf>,
    /// The collection mod whose demo song is the open document (taken from `demo_of` when the
    /// document changes).
    pub(crate) demo: Option<PathBuf>,
    /// A link's song and the mod it names (`?song=&mod=`): the mod is used once that song is
    /// the document.
    pub(crate) pending_mod: Option<(PathBuf, PathBuf)>,
    /// The link the page was loaded with, until the index is read and it is opened.
    pub(crate) initial: Option<crate::collection::Link>,
    /// The page was loaded with `radio=true` (task-338), until the index is read and radio mode
    /// is turned on (the address keeps the parameter meanwhile).
    pub(crate) initial_radio: bool,
    /// While a Back or Forward is being followed: the history entry it left.
    pub(crate) from: Option<i64>,
}

thread_local! {
    /// The number of the history entry shown: each entry this page pushes has its number in its
    /// state (`{n}`), so a Back or Forward knows its direction and size.
    static HIST_N: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn history() -> Option<web_sys::History> {
    window()?.history().ok()
}

/// The page's query string (`?song=...`), or "".
fn location_search() -> String {
    window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default()
}

fn state_n(state: &JsValue) -> i64 {
    js_sys::Reflect::get(state, &"n".into())
        .ok()
        .and_then(|n| n.as_f64())
        .unwrap_or(0.0) as i64
}

fn history_n() -> i64 {
    history()
        .and_then(|h| h.state().ok())
        .map_or(0, |s| state_n(&s))
}

/// Makes the address `query` on the page's path: a new history entry (`push`) or the current
/// one replaced.
fn set_url(query: &str, push: bool) {
    let (Some(w), Some(h)) = (window(), history()) else {
        return;
    };
    let Ok(path) = w.location().pathname() else {
        return;
    };
    let n = if push { HIST_N.get() + 1 } else { HIST_N.get() };
    let state = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&state, &"n".into(), &(n as f64).into());
    let url = format!("{path}{query}");
    let r = if push {
        h.push_state_with_url(&state, "", Some(&url))
    } else {
        h.replace_state_with_url(&state, "", Some(&url))
    };
    match r {
        Ok(()) => HIST_N.set(n),
        Err(e) => {
            web_sys::console::warn_1(&format!("OpenRB-338: the address: {}", js_text(e)).into())
        }
    }
}

/// Reports every Back and Forward (`Picked::Popstate`).
fn listen_popstate() {
    let Some(w) = window() else {
        return;
    };
    let f = Closure::<dyn Fn(web_sys::PopStateEvent)>::new(|e: web_sys::PopStateEvent| {
        picked(Picked::Popstate(
            crate::collection::Link::parse(&location_search()),
            state_n(&e.state()),
        ));
    });
    let _ = w.add_event_listener_with_callback("popstate", f.as_ref().unchecked_ref());
    f.forget();
}

// ---- the loading screen ----------------------------------------------------------------------

thread_local! {
    /// The loading screen is gone: the app is drawn and takes input.
    static LOADED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When the panel was first drawn whole (`Date.now()`, ms): the renderer's start window
    /// ends [`crate::web_renderer::START_WINDOW_MS`] after it (task-374).
    static LOADED_AT: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// Shows `what` on the page's loading screen (`#orb-loading`, which covers the page and takes
/// the input until [`loaded`]), with its bar at `fraction` (none: no bar).
pub fn loading(what: &str, fraction: Option<f64>) {
    let Some(doc) = document() else {
        return;
    };
    if let Some(t) = doc.get_element_by_id("orb-loading-text") {
        let text = match fraction {
            Some(f) => format!("{what}... {:.0}%", f * 100.0),
            None => format!("{what}..."),
        };
        t.set_text_content(Some(&text));
    }
    if let Some(b) = doc
        .get_element_by_id("orb-loading-bar")
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let w = fraction.map_or("0%".to_string(), |f| format!("{:.1}%", f * 100.0));
        let _ = b.style().set_property("width", &w);
    }
}

/// Shows or hides the loading screen (`#orb-loading`).
fn cover(shown: bool) {
    if let Some(e) = document()
        .and_then(|d| d.get_element_by_id("orb-loading"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = e
            .style()
            .set_property("display", if shown { "flex" } else { "none" });
    }
}

thread_local! {
    /// The parts of a redraw rasterized so far, while the loading screen covers it.
    static REDRAWN: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// After the start: a frame's slice of the part textures rasterized `done` parts that had no
/// texture of any size, and `left` such parts wait (a skin drawn for the first time, View >
/// Modern after a start in Classic). While any waits, the loading screen covers the panel with
/// the drawing's progress, as at the start: the page never shows a half-drawn panel. A few
/// such parts, done in one slice (the frame shows them whole), show nothing.
pub fn redraw_progress(done: usize, left: usize) {
    if !LOADED.get() {
        return;
    }
    let before = REDRAWN.get();
    if left == 0 {
        if before.is_some() {
            REDRAWN.set(None);
            cover(false);
            focus_canvas();
        }
        return;
    }
    let done = before.unwrap_or(0) + done;
    REDRAWN.set(Some(done));
    if before.is_none() {
        cover(true);
    }
    loading(
        "Drawing the panel",
        Some(done as f64 / (done + left) as f64),
    );
}

fn focus_canvas() {
    if let Some(c) = document()
        .and_then(|d| d.get_element_by_id("orb-canvas"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = c.focus();
    }
}

/// Hides the loading screen (kept for a redraw, [`redraw_progress`]) and gives the canvas the
/// keyboard.
fn loaded() {
    LOADED.set(true);
    if LOADED_AT.get().is_none() {
        LOADED_AT.set(Some(js_sys::Date::now()));
    }
    cover(false);
    focus_canvas();
}

// ---- the file pickers ------------------------------------------------------------------------

/// What a picker is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// File > Open: one song.
    Song,
    /// Mods > Choose File...: one mod.
    Mod,
    /// Mods > Choose Mods Folder...: a folder, whose mods become the Mods folder.
    ModsFolder,
}

impl Pick {
    /// The id of its `<input type=file>` (kept in the page, so a test can give it files).
    pub fn input_id(self) -> &'static str {
        match self {
            Pick::Song => "orb-pick-song",
            Pick::Mod => "orb-pick-mod",
            Pick::ModsFolder => "orb-pick-mods-folder",
        }
    }
}

/// What a save picker is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFor {
    /// File > Save As (and Save of a song with no place yet): the song.
    Song,
    /// File > Export audio: the loop as FLAC.
    Export,
}

/// Where the browser writes a saved file: the file handle the user chose in the browser's save
/// picker, or none (a download named `name`).
#[derive(Clone, Debug)]
pub struct SaveTarget {
    name: String,
    handle: Option<JsValue>,
    /// A download because the browser's save picker failed (not because it has none): the
    /// status says so, as the song is then not tied to a file (task-327).
    picker_failed: bool,
}

impl SaveTarget {
    /// A download named `name`.
    pub fn download(name: &str) -> Self {
        SaveTarget {
            name: safe_name(name),
            handle: None,
            picker_failed: false,
        }
    }

    /// The file's name, usable as one component of a memory path.
    pub fn file_name(&self) -> String {
        safe_name(&self.name)
    }
}

/// What the user picked, read into the memory file system.
#[derive(Clone, Debug)]
pub enum Picked {
    Song(PathBuf),
    /// A song whose unsaved-changes question was answered, once it and its mod are read
    /// (`App::web_fetch_and_open`).
    OpenNow(PathBuf),
    /// The demo song of this collection mod, once the mod is read (a `?mod=` link).
    Demo(PathBuf),
    /// This collection mod is the mod of the song a link opened, once the mod is read.
    LinkMod(PathBuf),
    /// The browser went Back or Forward (the History API): the link the address names now and
    /// the number of the history entry (`WebNav`).
    Popstate(Option<crate::collection::Link>, i64),
    Mod(PathBuf),
    /// The folder and the number of mods (`.rbm` files) in it.
    ModsFolder(PathBuf, usize),
    /// A file dropped onto the page: its name and bytes.
    Dropped(String, Vec<u8>),
    /// A menu command that waited for its mod to be read (`App::web_load_then`).
    Command(crate::menu::Cmd),
    /// What the status line shows while a picked folder is checked.
    Status(String),
    /// The collection index was read (the numbers of songs and mods) or not (task-174).
    Collection(Result<(usize, usize), String>),
    /// Where the browser's save picker (or the download fallback) says to write.
    SaveTo(SaveFor, SaveTarget),
    /// The save picker was closed without a choice.
    SaveCancelled(SaveFor),
    /// A save or an export was written: the file's name, what the status line adds, and the
    /// result.
    Written(SaveFor, String, &'static str, Result<(), String>),
    Error(String),
}

/// The audio checks' stand-ins for what an iPhone does (task-329, docs/web.md section 4.1):
/// `suspend`, `interrupt`, `close`, `stall` (the worklet stops), `hide` and `show`
/// ([`orb_player::web::WebOutput::debug`]).
#[cfg(feature = "app")]
pub fn debug_audio(what: &str) -> Result<(), String> {
    OUTPUT.with_borrow(|o| match o {
        Some(o) => o.debug(what),
        None => Err("no audio output".into()),
    })
}

/// Suspends the audio context, as a browser does before the first gesture (checks of the
/// resume, which a context running already would hide).
#[cfg(feature = "app")]
pub fn suspend_audio() {
    OUTPUT.with_borrow(|o| {
        if let Some(o) = o {
            let _ = o.context().suspend();
        }
    });
}

/// The state the last frame saw, as JSON ([`state`]).
#[cfg(feature = "app")]
pub fn state() -> String {
    let ctx = OUTPUT.with_borrow(|o| {
        o.as_ref().map(|o| {
            format!(
                concat!(
                    "\"context\":\"{}\",\"rebuilding\":{},\"events\":{:?},\"wake\":{},",
                    "\"media\":{},\"audible\":{},",
                    "\"rate\":{},\"worklet\":{},\"playback\":{},",
                    "\"loaded\":{},\"wasmMemory\":{}"
                ),
                o.recovery_state().0.as_str(),
                o.recovery_state().1,
                o.recovery_state().2,
                orb_player::web::wake::state(),
                orb_player::web::media::state(),
                o.audible(),
                o.context().sample_rate(),
                o.worklet_stats()
                    .and_then(|v| js_sys::JSON::stringify(&v).ok())
                    .and_then(|s| s.as_string())
                    .unwrap_or_else(|| "null".into()),
                // Chrome's `AudioContext.playbackStats` (underruns), where there is one
                js_sys::Reflect::get(o.context(), &"playbackStats".into())
                    .ok()
                    .filter(|v| v.is_object())
                    .map(|v| {
                        let n = |k: &str| {
                            js_sys::Reflect::get(&v, &k.into())
                                .ok()
                                .and_then(|x| x.as_f64())
                                .map_or("null".into(), |x| x.to_string())
                        };
                        format!(
                            "{{\"underrunEvents\":{},\"underrunDuration\":{}}}",
                            n("underrunEvents"),
                            n("underrunDuration")
                        )
                    })
                    .unwrap_or_else(|| "null".into()),
                LOADED.get(),
                wasm_bindgen::memory()
                    .unchecked_into::<js_sys::WebAssembly::Memory>()
                    .buffer()
                    .unchecked_into::<js_sys::ArrayBuffer>()
                    .byte_length()
            )
        })
    });
    let frame = STATE.with_borrow(|s| s.clone());
    let renderer = RENDERER.with_borrow(|s| {
        if s.is_empty() {
            "null".into()
        } else {
            js_sys::JSON::stringify(&s.as_str().into())
                .ok()
                .and_then(|j| j.as_string())
                .unwrap_or_else(|| "null".into())
        }
    });
    format!(
        "{{{},\"renderer\":{},{},{},{},{}}}",
        ctx.unwrap_or_else(|| "\"context\":null".into()),
        renderer,
        choice_state(),
        textures_state(),
        collection_state(),
        if frame.is_empty() {
            "\"frames\":null".into()
        } else {
            frame
        }
    )
}

thread_local! {
    /// The last frame's state ([`state`]): what the page's checks read (task-172).
    static STATE: RefCell<String> = const { RefCell::new(String::new()) };
    static PICKED: RefCell<Vec<Picked>> = const { RefCell::new(Vec::new()) };
    static CTX: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

/// Notes `p` for the next frame and has one drawn.
fn picked(p: Picked) {
    PICKED.with_borrow_mut(|v| v.push(p));
    CTX.with_borrow(|c| {
        if let Some(c) = c {
            c.request_repaint();
        }
    });
}

/// What was picked since the last call.
pub fn take_picked() -> Vec<Picked> {
    PICKED.with_borrow_mut(std::mem::take)
}

/// A file name usable as one component of a memory path.
fn safe_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    match n.as_str() {
        "" | "." | ".." => "unnamed".into(),
        _ => n,
    }
}

/// The `<input type=file>` of `kind`, made once and kept (hidden) in the page.
fn input(kind: Pick) -> Result<web_sys::HtmlInputElement, String> {
    let doc = document().ok_or("no document")?;
    if let Some(e) = doc.get_element_by_id(kind.input_id()) {
        return e.dyn_into().map_err(|_| "not an input".into());
    }
    let input: web_sys::HtmlInputElement = doc
        .create_element("input")
        .map_err(js_text)?
        .dyn_into()
        .map_err(|_| "not an input")?;
    input.set_type("file");
    input.set_id(kind.input_id());
    input
        .style()
        .set_property("display", "none")
        .map_err(js_text)?;
    match kind {
        Pick::Song => input.set_accept(".rbs"),
        Pick::Mod => input.set_accept(".rbm"),
        Pick::ModsFolder => {
            input.set_multiple(true);
            input.set_webkitdirectory(true);
        }
    }
    let target = input.clone();
    let on_change = Closure::<dyn Fn()>::new(move || {
        let Some(files) = target.files() else {
            return;
        };
        let files: Vec<web_sys::File> = (0..files.length()).filter_map(|i| files.get(i)).collect();
        // the same file picked again must fire `change` again
        target.set_value("");
        if files.is_empty() {
            return;
        }
        wasm_bindgen_futures::spawn_local(async move {
            picked(read_picked(kind, files).await.unwrap_or_else(Picked::Error));
        });
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
    doc.body()
        .ok_or("no body")?
        .append_child(&input)
        .map_err(js_text)?;
    Ok(input)
}

/// The bytes of a picked file.
async fn bytes_of(f: &web_sys::File) -> Result<Vec<u8>, String> {
    let buf = wasm_bindgen_futures::JsFuture::from(f.array_buffer())
        .await
        .map_err(|e| format!("{}: cannot read: {}", f.name(), js_text(e)))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// Where the bytes of a lazy file (`orb_cli::fs::insert_lazy`) come from.
#[derive(Clone, Debug)]
enum Source {
    /// A mod of a picked mods folder: the browser's handle of the file.
    Picked(web_sys::File),
    /// A file of the rb-songs or rb-mods collection: downloaded and checked (task-174).
    Remote(crate::collection::File),
}

thread_local! {
    /// The sources of the files not read yet (`orb_cli::fs::insert_lazy`), by path.
    static LAZY: RefCell<std::collections::HashMap<PathBuf, Source>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Bytes `start..end` of a picked file (the browser reads that part only).
async fn slice_of(f: &web_sys::File, start: f64, end: f64) -> Option<Vec<u8>> {
    let blob = f.slice_with_f64_and_f64(start, end).ok()?;
    let buf = wasm_bindgen_futures::JsFuture::from(blob.array_buffer())
        .await
        .ok()?;
    Some(js_sys::Uint8Array::new(&buf).to_vec())
}

/// The INFO of a mod file, with the checks of `rbm::Rbm::parse` and without reading the
/// samples: [`rbm::Walk`] (the parse's own walk) is given the slices it asks for, the CAT
/// header, every chunk header, the start of every `EMBF` up to its name's NUL and the INFO body.
/// `None` for a file the parse refuses or that has no 1280-byte INFO, as natively.
/// Each read takes at least [`READ_AHEAD`] bytes (to the file's end), so a chunk header and the
/// `EMBF` name after it are one read: a browser's read of a slice costs about a millisecond
/// whatever its size.
async fn mod_info_of(f: &web_sys::File) -> Option<rbm::Info> {
    let size = f.size() as usize;
    let mut w = rbm::Walk::new(size);
    let (mut start, mut buf) = (0usize, Vec::new());
    while let rbm::Want::Bytes { at, len } = w.want() {
        if at < start || at + len > start + buf.len() {
            let end = (at + len.max(READ_AHEAD)).min(size);
            buf = slice_of(f, at as f64, end as f64).await?;
            start = at;
        }
        w.feed(buf.get(at - start..at - start + len)?).ok()?;
    }
    w.finish().ok()?.info
}

/// The least a lazy read of a mod takes (`mod_info_of`).
const READ_AHEAD: usize = 1024;

/// How many mods of a picked folder are checked at once: the browser's reads overlap (326 mods:
/// 81 s one by one, 4.5 s 32 at a time, 3.5 s 128 at a time).
const PARALLEL_CHECKS: usize = 128;

/// Reads the picked `files` into the memory file system.
async fn read_picked(kind: Pick, files: Vec<web_sys::File>) -> Result<Picked, String> {
    match kind {
        Pick::Song | Pick::Mod => {
            let f = &files[0];
            let path = Path::new(SONGS_DIR).join(safe_name(&f.name()));
            orb_cli::fs::write(&path, &bytes_of(f).await?).map_err(|e| e.to_string())?;
            Ok(if kind == Pick::Song {
                Picked::Song(path)
            } else {
                Picked::Mod(path)
            })
        }
        Pick::ModsFolder => {
            // `webkitRelativePath` is `<folder>/<path in it>`; a file given without one (a
            // test's) counts as in the folder "Picked"
            let rel = |f: &web_sys::File| {
                js_sys::Reflect::get(f, &"webkitRelativePath".into())
                    .ok()
                    .and_then(|v| v.as_string())
                    .unwrap_or_default()
            };
            let top = files
                .iter()
                .find_map(|f| {
                    let r = rel(f);
                    r.split_once('/').map(|(t, _)| t.to_string())
                })
                .unwrap_or_else(|| "Picked".into());
            let dir = Path::new(MODS_DIR).join(safe_name(&top));
            orb_cli::fs::remove_dir_all(&dir);
            orb_cli::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            LAZY.with_borrow_mut(|l| l.retain(|p, _| !p.starts_with(&dir)));
            let mut mods = Vec::new();
            for f in &files {
                let r = rel(f);
                let inner = r
                    .split_once('/')
                    .map_or_else(|| f.name(), |(_, i)| i.to_string());
                // only the mods at the top are kept: the Mods folder's rules read its top
                // level only (`orb_cli::mods::scan`)
                let is_mod = Path::new(&inner)
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("rbm"));
                if !is_mod || inner.contains('/') {
                    continue;
                }
                // A mods folder can be large (a collection of 326 mods is 1 GB): a mod is not
                // read now, only its INFO (the Mods menu's name), and the browser's file handle
                // is kept; its bytes are read when a song or the Mods menu uses it
                // (`App::web_load_then`).
                mods.push((dir.join(safe_name(&inner)), f.clone()));
            }
            let n = mods.len();
            // the mods are checked [`PARALLEL_CHECKS`] at a time, the status line counting
            let queue = std::rc::Rc::new(RefCell::new(std::collections::VecDeque::from(mods)));
            let done = std::rc::Rc::new(std::cell::Cell::new(0usize));
            let workers = js_sys::Array::new();
            for _ in 0..PARALLEL_CHECKS.min(n) {
                let (queue, done, top) = (queue.clone(), done.clone(), top.clone());
                workers.push(&wasm_bindgen_futures::future_to_promise(async move {
                    loop {
                        let Some((path, f)) = queue.borrow_mut().pop_front() else {
                            return Ok(JsValue::UNDEFINED);
                        };
                        let info = mod_info_of(&f).await;
                        orb_cli::fs::insert_lazy(&path, f.size() as u64, info);
                        LAZY.with_borrow_mut(|l| l.insert(path, Source::Picked(f)));
                        done.set(done.get() + 1);
                        if done.get() % 16 == 0 {
                            picked(Picked::Status(format!(
                                "Reading the mods folder {top} ... {} of {n}",
                                done.get()
                            )));
                        }
                    }
                }));
            }
            wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&workers))
                .await
                .map_err(js_text)?;
            Ok(Picked::ModsFolder(dir, n))
        }
    }
}

/// Opens the browser's file picker for `kind`; what is picked arrives in [`take_picked`]
/// (`App::web_frame` acts on it). The browser opens a picker only shortly after a click or a
/// key press, which a menu item is.
pub fn pick(kind: Pick) {
    match input(kind) {
        Ok(i) => i.click(),
        Err(e) => picked(Picked::Error(format!("cannot open the file picker: {e}"))),
    }
}

// ---- the save picker ------------------------------------------------------------------------

/// The browser's `showSaveFilePicker` (Chrome, Edge, Opera, Brave; not Firefox or Safari), if it
/// has one.
fn save_picker() -> Option<(web_sys::Window, js_sys::Function)> {
    let w = window()?;
    let f = js_sys::Reflect::get(&w, &"showSaveFilePicker".into()).ok()?;
    let f = f.dyn_into::<js_sys::Function>().ok()?;
    Some((w, f))
}

/// Asks the browser where to save `suggested` for `what`: its save picker, where it has one;
/// else (or when the picker cannot open) a download named `suggested`. The answer arrives as
/// [`Picked::SaveTo`] or [`Picked::SaveCancelled`]. As [`pick`], the picker opens only shortly
/// after a click or a key press.
pub fn pick_save(what: SaveFor, suggested: &str) {
    let mut fallback = SaveTarget::download(suggested);
    let Some((w, f)) = save_picker() else {
        picked(Picked::SaveTo(what, fallback));
        return;
    };
    let (description, mime, ext) = match what {
        SaveFor::Song => ("ReBirth song", "application/octet-stream", ".rbs"),
        SaveFor::Export => ("FLAC audio", "audio/flac", ".flac"),
    };
    let accept = js_sys::Object::new();
    let set = |o: &JsValue, k: &str, v: &JsValue| {
        let _ = js_sys::Reflect::set(o, &k.into(), v);
    };
    set(&accept, mime, &js_sys::Array::of1(&ext.into()));
    let kind = js_sys::Object::new();
    set(&kind, "description", &description.into());
    set(&kind, "accept", &accept);
    let opts = js_sys::Object::new();
    set(&opts, "suggestedName", &fallback.name.clone().into());
    set(&opts, "types", &js_sys::Array::of1(&kind));
    let promise = match f.call1(&w, &opts) {
        Ok(p) => js_sys::Promise::resolve(&p),
        Err(e) => {
            web_sys::console::warn_1(&e);
            fallback.picker_failed = true;
            picked(Picked::SaveTo(what, fallback));
            return;
        }
    };
    wasm_bindgen_futures::spawn_local(async move {
        match wasm_bindgen_futures::JsFuture::from(promise).await {
            Ok(handle) => {
                let name = js_sys::Reflect::get(&handle, &"name".into())
                    .ok()
                    .and_then(|n| n.as_string())
                    .unwrap_or_else(|| fallback.name.clone());
                picked(Picked::SaveTo(
                    what,
                    SaveTarget {
                        name,
                        handle: Some(handle),
                        picker_failed: false,
                    },
                ));
            }
            Err(e) => {
                let name = js_sys::Reflect::get(&e, &"name".into())
                    .ok()
                    .and_then(|n| n.as_string());
                if name.as_deref() == Some("AbortError") {
                    picked(Picked::SaveCancelled(what));
                } else {
                    // no user gesture any more, a blocked picker: the download instead
                    web_sys::console::warn_1(&e);
                    let mut fallback = fallback;
                    fallback.picker_failed = true;
                    picked(Picked::SaveTo(what, fallback));
                }
            }
        }
    });
}

/// Calls `obj.method(...args)` and waits for the promise it returns.
async fn call_await(obj: &JsValue, method: &str, args: &js_sys::Array) -> Result<JsValue, JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(obj, &method.into())?.dyn_into()?;
    let p = f.apply(obj, args)?;
    wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(&p)).await
}

/// Writes `bytes` to `target` (its file handle, or a download); the result arrives as
/// [`Picked::Written`].
pub fn write_target(what: SaveFor, target: &SaveTarget, bytes: Vec<u8>) {
    let name = target.name.clone();
    let Some(handle) = target.handle.clone() else {
        let r = download(&name, &bytes).map_err(|e| format!("the download failed: {e}"));
        let how = if target.picker_failed {
            " (downloaded: the browser's save picker failed)"
        } else {
            " (downloaded)"
        };
        picked(Picked::Written(what, name, how, r));
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        let r = async {
            let w = call_await(&handle, "createWritable", &js_sys::Array::new()).await?;
            let data = js_sys::Uint8Array::from(bytes.as_slice());
            call_await(&w, "write", &js_sys::Array::of1(&data)).await?;
            call_await(&w, "close", &js_sys::Array::new()).await?;
            Ok::<(), JsValue>(())
        }
        .await
        .map_err(js_text);
        picked(Picked::Written(what, name, "", r));
    });
}

// ---- the panic hook --------------------------------------------------------------------------

/// The text of the page's error box after a panic (as the native box's, `crash::box_text`,
/// without the crash log: the console has the message and the stack).
pub fn box_text(message: &str, location: Option<&str>) -> String {
    let at = location.map(|l| format!(" ({l})")).unwrap_or_default();
    format!(
        "OpenRB-338 stopped because of an internal error. The browser's console has the \
         details.\n\n{message}{at}\n\nUnsaved changes were lost. Reload the page to start again."
    )
}

/// Shows `text` in the page's error box (the `#orb-error` element with its `#orb-error-text`).
fn show_error_box(text: &str) {
    let Some(doc) = document() else {
        return;
    };
    if let Some(t) = doc.get_element_by_id("orb-error-text") {
        t.set_text_content(Some(text));
    }
    if let Some(b) = doc.get_element_by_id("orb-error") {
        let _ = b.class_list().add_1("shown");
    }
}

/// Chains a hook to the one installed before (eframe's, which logs the message and the stack to
/// the console): it logs the version and shows the page's error box. `version` is the About
/// box's.
pub fn install_panic_hook(version: &'static str) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let p = info.payload();
        let message = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let location = info.location().map(|l| l.to_string());
        web_sys::console::error_1(
            &format!(
                "OpenRB-338 {version}: panic: {message} ({})",
                location.as_deref().unwrap_or("?")
            )
            .into(),
        );
        show_error_box(&box_text(&message, location.as_deref()));
    }));
}

// ---- the player ------------------------------------------------------------------------------

/// The link's port on the web: the UI half of the worklet's player (docs/web.md section 2).
struct WebPort(orb_player::remote::Player);

impl crate::link::Port for WebPort {
    fn send(&mut self, c: orb_player::Command) -> Result<(), orb_player::Command> {
        self.0.send(c)
    }

    fn snapshot(&mut self) -> &orb_player::Snapshot {
        self.0.snapshot()
    }

    fn tracks(&mut self) -> &orb_player::Tracks {
        self.0.tracks()
    }

    fn collect_garbage(&mut self) {
        self.0.collect_garbage();
    }

    fn build(
        &self,
        song: &orb_engine::song::Song,
        samples: Option<std::sync::Arc<orb_engine::samples::SampleSet>>,
    ) -> Result<Box<orb_engine::frame::Engine>, orb_engine::frame::LoadRefused> {
        self.0.build(song, samples)
    }

    fn build_new(
        &self,
        samples: Option<std::sync::Arc<orb_engine::samples::SampleSet>>,
    ) -> Box<orb_engine::frame::Engine> {
        self.0.build_new(samples)
    }

    fn set_mod(
        &mut self,
        samples: std::sync::Arc<orb_engine::samples::SampleSet>,
    ) -> Result<(), orb_player::Command> {
        self.0.set_mod(samples)
    }

    /// The snapshot that shows the commands is told by [`WebPort::unapplied`], not by frames.
    fn follow_frames(&self) -> u64 {
        0
    }

    fn unapplied(&self) -> u64 {
        self.0.unapplied()
    }

    fn take_errors(&mut self) -> Vec<String> {
        self.0.take_errors()
    }

    fn stop_offline(&mut self) {
        self.0.stop_offline();
    }

    fn reconnect(
        &mut self,
        transport: Box<dyn orb_player::remote::Transport>,
        samples: Option<std::sync::Arc<orb_engine::samples::SampleSet>>,
    ) -> Option<Vec<orb_player::Command>> {
        Some(self.0.reconnect(transport, samples))
    }
}

#[cfg(feature = "app")]
thread_local! {
    /// The audio output, open for the page's life.
    static OUTPUT: RefCell<Option<orb_player::web::WebOutput>> = const { RefCell::new(None) };
    static RUNNER: RefCell<Option<eframe::WebRunner>> = const { RefCell::new(None) };
    /// wgpu's adapter: backend, device type and name (`state`'s `renderer`).
    static RENDERER: RefCell<String> = const { RefCell::new(String::new()) };
}

#[cfg(feature = "app")]
thread_local! {
    /// The device's `max_texture_dimension_2d` (0 before the renderer starts).
    static TEXTURE_LIMIT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The largest texture of the page so far (egui's and the canvas's), and the canvas's
    /// drawing buffer in the last frame.
    static LARGEST_TEXTURE: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0, 0]) };
    static CANVAS_SIZE: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0, 0]) };
    /// The canvas's CSS max size set last ([`renderer_frame`]).
    static CANVAS_MAX: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// The wgpu errors no error scope caught ([`uncaptured_error`]).
    static GPU_ERRORS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The WebGPU device was lost ([`device_lost`]).
    static DEVICE_LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The page is being left or reloaded (between `pagehide` and `pageshow`): a lost device
    /// shows no box then.
    static PAGE_HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `?debug-device-lost` destroyed the device: its `Destroyed` reason shows the box.
    static DEBUG_DESTROYED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How the page chose its renderer (task-374).
    static CHOICE: RefCell<crate::web_renderer::Choice> =
        const { RefCell::new(crate::web_renderer::Choice::Auto) };
    /// The renderer is WebGPU (wgpu's `BrowserWebGpu` adapter): a failure can fall back.
    static WEBGPU: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The automatic fallback is on (off under `?debug-gpu-error` and `?debug-device-lost`,
    /// which test their boxes).
    static AUTO_FALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The page is switching to WebGL2 ([`use_webgl`]): no other box, no second switch.
    static FALLING_BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The WebGPU surface reported `Lost` so far ([`surface_status`]).
    static SURFACE_LOST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "app")]
/// The `Lost` surface statuses in the start window that make the page fall back (one may be
/// passing; eframe makes a new surface after each).
const SURFACE_LOST_FALLBACK: u32 = 3;

#[cfg(feature = "app")]
/// Switches the page to WebGL2 (task-374, docs/web.md section 7.7): the choice remembered for
/// this browser under [`crate::web_renderer::RENDERER_KEY`] (a blocked storage only logs), and
/// the page loaded again with `webgl=fallback` in its query, so it draws with WebGL2 whether the
/// browser kept the choice or not; a WebGL2 page never falls back, so this cannot loop. Once
/// per page; nothing on a WebGL2-only page.
fn use_webgl(reason: &str) {
    if FALLING_BACK.get() || CHOICE.with_borrow(|c| c.webgl_only()) {
        return;
    }
    FALLING_BACK.set(true);
    let value = crate::web_renderer::remembered_text(reason);
    let kept = match storage_set(crate::web_renderer::RENDERER_KEY, &value) {
        Ok(()) if storage_get(crate::web_renderer::RENDERER_KEY).as_deref() == Some(&value) => {
            "remembered for this browser".to_string()
        }
        Ok(()) => "not remembered: the browser did not keep it".to_string(),
        Err(e) => format!("not remembered: {e}"),
    };
    web_sys::console::warn_1(
        &format!(
            "OpenRB-338: switching to WebGL2 ({kept}): {}",
            reason.trim_end()
        )
        .into(),
    );
    let Some(w) = window() else {
        return;
    };
    let href = w.location().href().unwrap_or_default();
    if let Err(e) = w
        .location()
        .replace(&crate::web_renderer::fallback_url(&href))
    {
        web_sys::console::error_1(
            &format!("OpenRB-338: cannot load the page again: {}", js_text(e)).into(),
        );
    }
}

#[cfg(feature = "app")]
/// A WebGPU failure (`reason`, its text): in the start window, with the automatic fallback on,
/// the page switches to WebGL2 ([`use_webgl`]) and says so in its error box; true when the
/// failure needs no box of its own (also while the page is switching already).
fn renderer_failure(reason: &str) -> bool {
    if FALLING_BACK.get() {
        return true;
    }
    if !WEBGPU.get()
        || !AUTO_FALLBACK.get()
        || CHOICE.with_borrow(|c| c.webgl_only())
        || !crate::web_renderer::in_start_window(LOADED_AT.get(), js_sys::Date::now())
    {
        return false;
    }
    show_switching_box(reason);
    use_webgl(reason);
    true
}

#[cfg(feature = "app")]
/// The error box's note while the page loads again with WebGL2, without its buttons.
fn show_switching_box(reason: &str) {
    if let Some(l) = document().and_then(|d| d.get_element_by_id("orb-loading")) {
        l.remove();
    }
    show_error_box(&crate::web_renderer::switching_text(reason));
    if let Some(d) = document() {
        for id in ["orb-error-webgl", "orb-error-reload"] {
            if let Some(b) = d.get_element_by_id(id) {
                let _ = b.set_attribute("hidden", "");
            }
        }
    }
}

#[cfg(feature = "app")]
/// Shows the renderer's error box (a wgpu error, a lost device) with its "Try compatibility
/// mode (WebGL)" button when the renderer is WebGPU (task-374); `reason` is the failure's text.
fn show_renderer_box(text: &str, reason: &str) {
    show_error_box(text);
    let Some(b) = document().and_then(|d| d.get_element_by_id("orb-error-webgl")) else {
        return;
    };
    if !WEBGPU.get() || CHOICE.with_borrow(|c| c.webgl_only()) {
        return;
    }
    let _ = b.remove_attribute("hidden");
    if let Some(b) = b.dyn_ref::<web_sys::HtmlElement>() {
        let reason = reason.to_string();
        let f = Closure::<dyn Fn()>::new(move || {
            use_webgl(&format!("The error box's button, after: {reason}"))
        });
        b.set_onclick(Some(f.as_ref().unchecked_ref()));
        f.forget();
    }
}

#[cfg(feature = "app")]
/// eframe's surface status hook (wrapping egui-wgpu's): `Lost` statuses of a WebGPU surface (its
/// `configure` threw or `getCurrentTexture` failed) in the start window fall back to WebGL2.
fn surface_status(status: &eframe::wgpu::CurrentSurfaceTexture) {
    if !matches!(status, eframe::wgpu::CurrentSurfaceTexture::Lost)
        || !WEBGPU.get()
        || PAGE_HIDDEN.get()
    {
        return;
    }
    let n = SURFACE_LOST.get() + 1;
    SURFACE_LOST.set(n);
    web_sys::console::warn_1(&format!("OpenRB-338: the WebGPU surface was lost ({n})").into());
    if n >= SURFACE_LOST_FALLBACK {
        renderer_failure(
            "The WebGPU surface was lost again and again (its configure or getCurrentTexture \
             failed; the console has the browser's error).",
        );
    }
}

#[cfg(feature = "app")]
/// `state`'s `rendererChoice` (`auto`, `webgl` or `fallback`) and `fallbackReason` (the
/// fallback's reason, or null).
fn choice_state() -> String {
    CHOICE.with_borrow(|c| {
        let reason = match c {
            // (an empty reason, the storage did not keep it: null)
            crate::web_renderer::Choice::Fallback(r) if !r.is_empty() => {
                js_sys::JSON::stringify(&r.into())
                    .ok()
                    .and_then(|j| j.as_string())
                    .unwrap_or_else(|| "null".into())
            }
            _ => "null".into(),
        };
        format!(
            "\"rendererChoice\":\"{}\",\"fallbackReason\":{reason}",
            c.name()
        )
    })
}

#[cfg(feature = "app")]
/// The console lines of uncaptured wgpu errors at most (one may come every frame).
const GPU_ERRORS_LOGGED: u32 = 10;

#[cfg(feature = "app")]
/// A wgpu error no error scope caught (the device's handler, task-362): logged, and the first
/// one is shown in the page's error box with its text (one box, however many come).
fn uncaptured_error(error: &str) {
    let n = GPU_ERRORS.get() + 1;
    GPU_ERRORS.set(n);
    if n <= GPU_ERRORS_LOGGED {
        web_sys::console::error_1(&format!("OpenRB-338: wgpu error {n}: {error}").into());
    }
    if n == GPU_ERRORS_LOGGED {
        web_sys::console::error_1(&"OpenRB-338: further wgpu errors are not logged".into());
    }
    // in the start window WebGPU falls back to WebGL2 (task-374)
    if renderer_failure(error) {
        return;
    }
    // (after a lost device its box stays: the loss says more than what follows from it)
    if n == 1 && !DEVICE_LOST.get() {
        if let Some(l) = document().and_then(|d| d.get_element_by_id("orb-loading")) {
            l.remove();
        }
        show_renderer_box(&crate::web_renderer::uncaptured_error(error), error);
    }
}

#[cfg(feature = "app")]
/// The WebGPU device was lost (task-363, the device's lost callback: the `GPUDevice.lost`
/// promise resolved): neither egui-wgpu nor eframe makes a new device, so the canvas would stay
/// dark. Logged, and the page's error box says so, once, with the loading screen removed. The
/// page never destroys its device (wgpu's WebGPU device does nothing when dropped), so a
/// `Destroyed` reason is shown only for `?debug-device-lost`; nor is a loss shown while the
/// page is being left or reloaded.
fn device_lost(reason: eframe::wgpu::DeviceLostReason, message: &str) {
    web_sys::console::error_1(
        &format!("OpenRB-338: the WebGPU device was lost ({reason:?}): {message}").into(),
    );
    let destroyed = reason == eframe::wgpu::DeviceLostReason::Destroyed;
    if DEVICE_LOST.get() || PAGE_HIDDEN.get() || (destroyed && !DEBUG_DESTROYED.get()) {
        return;
    }
    DEVICE_LOST.set(true);
    // in the start window WebGPU falls back to WebGL2 (task-374)
    if renderer_failure(&format!(
        "The WebGPU device was lost ({reason:?}): {message}"
    )) {
        return;
    }
    if let Some(l) = document().and_then(|d| d.get_element_by_id("orb-loading")) {
        l.remove();
    }
    show_renderer_box(
        &crate::web_renderer::device_lost(message),
        &format!("The WebGPU device was lost ({reason:?}): {message}"),
    );
}

#[cfg(feature = "app")]
/// Notes the page being left or reloaded (`pagehide`) and shown again (`pageshow`, from the
/// back-forward cache), for [`device_lost`].
fn listen_pagehide() {
    let Some(w) = window() else {
        return;
    };
    for (event, hidden) in [("pagehide", true), ("pageshow", false)] {
        let f = Closure::<dyn Fn()>::new(move || PAGE_HIDDEN.set(hidden));
        let _ = w.add_event_listener_with_callback(event, f.as_ref().unchecked_ref());
        f.forget();
    }
}

#[cfg(feature = "app")]
/// Keeps the canvas's drawing buffer, the surface texture eframe configures every frame, within
/// the device's texture limit (task-362; wgpu refuses a larger surface, and its GL backend then
/// panics): its CSS max size at the current DPR, for eframe's resize observer, and its buffer
/// made smaller at once when it is over the limit already (the first frame, a DPR change).
/// Called when the device is made, before the first frame, and in every frame.
fn clamp_canvas() -> Option<web_sys::HtmlCanvasElement> {
    let canvas = document()
        .and_then(|d| d.get_element_by_id("orb-canvas"))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())?;
    let limit = TEXTURE_LIMIT.get();
    if limit == 0 {
        return Some(canvas);
    }
    let dpr = window().map_or(1.0, |w| w.device_pixel_ratio());
    let max = crate::web_renderer::canvas_max_css(limit, dpr);
    if CANVAS_MAX.get() != max {
        CANVAS_MAX.set(max);
        let style = canvas.style();
        let _ = style.set_property("max-width", &format!("{max}px"));
        let _ = style.set_property("max-height", &format!("{max}px"));
    }
    if canvas.width() > limit {
        canvas.set_width(limit);
    }
    if canvas.height() > limit {
        canvas.set_height(limit);
    }
    Some(canvas)
}

#[cfg(feature = "app")]
/// The renderer's part of a frame (task-362): the canvas kept within the texture limit
/// ([`clamp_canvas`]; the part textures are capped at the limit where they are made,
/// `app::part_texture`), and the largest texture so far noted for `state`.
fn renderer_frame(ctx: &egui::Context) {
    let Some(canvas) = clamp_canvas() else {
        return;
    };
    let size = [canvas.width(), canvas.height()];
    CANVAS_SIZE.set(size);
    let mut big = crate::web_renderer::larger(LARGEST_TEXTURE.get(), size);
    for (_, meta) in ctx.tex_manager().read().allocated() {
        let s = [meta.size[0] as u32, meta.size[1] as u32];
        big = crate::web_renderer::larger(big, s);
    }
    LARGEST_TEXTURE.set(big);
}

#[cfg(feature = "app")]
/// `state`'s `textures`: the limit, the largest so far and the canvas, the uncaptured wgpu
/// errors, and whether the WebGPU device was lost.
fn textures_state() -> String {
    let [lw, lh] = LARGEST_TEXTURE.get();
    let [cw, ch] = CANVAS_SIZE.get();
    format!(
        "\"textures\":{{\"limit\":{},\"largest\":[{lw},{lh}],\"canvas\":[{cw},{ch}]}},\
         \"gpuErrors\":{},\"deviceLost\":{}",
        match TEXTURE_LIMIT.get() {
            0 => "null".to_string(),
            n => n.to_string(),
        },
        GPU_ERRORS.get(),
        DEVICE_LOST.get()
    )
}

/// Starts the page: the panel on `canvas`, the audio with the worklet module at `worklet_url`
/// (relative to the page, so any sub-path works). The page's query `?debug-panic` panics in the
/// first frame on purpose (the error box's test, as the native `--debug-panic-window`);
/// `?debug-gpu-error` makes an uncaptured wgpu error and `?debug-device-lost` destroys the WebGPU
/// device (task-362, task-363); `?debug-webgpu-fail[=error|lost|start]` makes WebGPU fail at the
/// start, the WebGL2 fallback's test, and `?webgpu` clears its remembered choice (task-374).
#[cfg(feature = "app")]
pub async fn start(canvas: web_sys::HtmlCanvasElement, worklet_url: &str) -> Result<(), JsValue> {
    use std::sync::Arc;

    let runner = eframe::WebRunner::new();
    install_panic_hook(crate::about::VERSION);
    for d in [SONGS_DIR, MODS_DIR] {
        let _ = orb_cli::fs::create_dir_all(Path::new(d));
    }
    // the pickers' inputs are in the page from the start (a check can give them files)
    for kind in [Pick::Song, Pick::Mod, Pick::ModsFolder] {
        input(kind).map_err(|e| JsValue::from_str(&e))?;
    }
    let debug_panic = window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.split(['?', '&']).any(|p| p == "debug-panic"));
    let debug_gpu_error = window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.split(['?', '&']).any(|p| p == "debug-gpu-error"));
    let debug_device_lost = window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.split(['?', '&']).any(|p| p == "debug-device-lost"));
    let mut settings = crate::settings::Settings::load();
    // ?skin=classic or ?skin=modern: this load's skin, not the saved setting (task-326)
    let search = location_search();
    match crate::settings::Theme::from_query(&search) {
        Ok(Some(t)) => {
            settings.set_theme_for_session(t);
        }
        Ok(None) => {}
        Err(v) => web_sys::console::warn_1(
            &format!("OpenRB-338: ?skin={v}: not a skin (classic or modern), ignored").into(),
        ),
    }
    let initial_link = crate::collection::Link::parse(&search);
    let initial_radio = crate::collection::radio_param(&search);
    HIST_N.set(history_n());
    listen_popstate();
    // the mods source of a page load is the mod collection (the user's decision of
    // 2026-11-27): a picked mods folder is for its session only, and the collection's mods
    // join the folder when the index is read (`load_index`)
    let _ = orb_cli::fs::create_dir_all(Path::new(COLLECTION_MODS));
    settings.mods_dir = Some(PathBuf::from(COLLECTION_MODS));
    load_index();
    loading("Starting the audio", None);
    let out = orb_player::web::WebOutput::start(worklet_url).await?;
    // a gesture rebuilds a context or worklet that cannot play; the frame gives the new one
    // the song (`App::web_audio_frame`, task-329)
    out.enable_rebuild();
    out.set_notify(Box::new(repaint));
    orb_player::web::media::set_notify(Box::new(repaint));
    let debug_audio = window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.split(['?', '&']).any(|p| p == "debug-audio"));
    // iOS and iPadOS WebKit stop the song when the page is hidden (an in-app browser's page
    // lives on after its view closes: task-329, the user's decision of 2026-11-28); `?ios` forces
    // it, for the checks on a desktop browser
    let forced_ios = window()
        .and_then(|w| w.location().search().ok())
        .is_some_and(|q| q.split(['?', '&']).any(|p| p == "ios"));
    let ios = window().is_some_and(|w| {
        let n = w.navigator();
        orb_player::recovery::ios_webkit(&n.user_agent().unwrap_or_default(), n.max_touch_points())
    });
    out.set_stop_on_hidden(forced_ios || ios);
    web_sys::console::log_1(
        &format!(
            "OpenRB-338: a hidden page {} the song{}",
            if forced_ios || ios { "stops" } else { "plays" },
            if forced_ios { " (?ios)" } else { "" }
        )
        .into(),
    );
    loading("Drawing the panel", None);
    let tables = Arc::new(orb_engine::tables::Tables::new());
    let samples = Some(rbm::standard::builtin_samples());
    let player =
        orb_player::remote::Player::new(tables.clone(), samples.clone(), Box::new(out.transport()));
    OUTPUT.with_borrow_mut(|o| *o = Some(out));
    let link = crate::link::Link::with_port(Box::new(WebPort(player)), tables, samples.clone());
    // WebGPU, else WebGL2 (egui-wgpu's default, `web_renderer`); `?webgl` or the fallback's
    // choice: WebGL2 only; `?webgpu` clears the fallback's choice (task-374)
    if crate::web_renderer::webgpu_param(&search) {
        storage_remove(crate::web_renderer::RENDERER_KEY);
    }
    let choice = crate::web_renderer::choice(
        &search,
        storage_get(crate::web_renderer::RENDERER_KEY).as_deref(),
    );
    web_sys::console::log_1(
        &format!(
            "OpenRB-338: renderer choice: {}{}",
            choice.name(),
            match &choice {
                crate::web_renderer::Choice::Fallback(r) => format!(" ({r})"),
                _ => String::new(),
            }
        )
        .into(),
    );
    let webgl_only = choice.webgl_only();
    CHOICE.with_borrow_mut(|c| *c = choice);
    AUTO_FALLBACK.set(!debug_gpu_error && !debug_device_lost);
    let debug_fail = crate::web_renderer::debug_fail_param(&search);
    let mut options = eframe::WebOptions::default();
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    if webgl_only {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::GL;
    }
    // a lost WebGPU surface in the start window falls back too (`surface_status`)
    let egui_status = options.wgpu_options.on_surface_status.clone();
    options.wgpu_options.on_surface_status = Arc::new(move |s| {
        surface_status(s);
        egui_status(s)
    });
    // egui-wgpu's device, but its texture limit no more than the adapter's (egui-wgpu asks for
    // 8192 whatever the adapter has) and `?max-texture=N`'s (task-362)
    let egui_device = setup.device_descriptor.clone();
    let query = search.clone();
    setup.device_descriptor = Arc::new(move |adapter| {
        let mut d = egui_device(adapter);
        d.required_limits.max_texture_dimension_2d =
            crate::web_renderer::texture_limit(adapter.limits().max_texture_dimension_2d, &query);
        // the adapter wgpu chose: WebGPU, or WebGL2 when WebGPU has no adapter; a start error
        // after it falls back only for WebGPU (task-374)
        let webgpu = adapter.get_info().backend == eframe::wgpu::Backend::BrowserWebGpu;
        WEBGPU.set(webgpu);
        // `?debug-webgpu-fail=start`: more than the WebGPU adapter has, so the start fails
        if debug_fail == Some(crate::web_renderer::DebugFail::Start) && webgpu {
            d.required_limits.max_texture_dimension_2d =
                adapter.limits().max_texture_dimension_2d.saturating_add(1);
        }
        d
    });
    options.wgpu_options.wgpu_setup = eframe::egui_wgpu::WgpuSetup::CreateNew(setup);
    let started = runner
        .start(
            canvas,
            options,
            Box::new(move |cc| {
                if let Some(rs) = &cc.wgpu_render_state {
                    let i = rs.adapter.get_info();
                    let r = format!("{:?} {:?} {}", i.backend, i.device_type, i.name);
                    web_sys::console::log_1(&format!("OpenRB-338: renderer: wgpu {r}").into());
                    RENDERER.with_borrow_mut(|s| *s = r);
                    let limit = rs.device.limits().max_texture_dimension_2d;
                    web_sys::console::log_1(&format!("OpenRB-338: texture limit: {limit}").into());
                    TEXTURE_LIMIT.set(limit);
                    clamp_canvas();
                    // an error no error scope caught: the error box (the browser's WebGPU only
                    // logs it; wgpu's own GL backend would panic)
                    rs.device
                        .on_uncaptured_error(Arc::new(|e| uncaptured_error(&e.to_string())));
                    // a lost WebGPU device: the error box (task-363); WebGL2's lost context
                    // has index.html's `webglcontextlost` handler
                    let webgpu = i.backend == eframe::wgpu::Backend::BrowserWebGpu;
                    WEBGPU.set(webgpu);
                    if webgpu {
                        listen_pagehide();
                        rs.device
                            .set_device_lost_callback(|r, m| device_lost(r, &m));
                        // `?debug-device-lost`: the device destroyed by a fixed 3 s timer set
                        // with the callback, whether a frame was drawn or not (its test);
                        // `?debug-webgpu-fail=lost` after 1 s, the fallback's test (task-374)
                        if debug_device_lost {
                            destroy_later(&rs.device, 3000, "?debug-device-lost");
                        } else if debug_fail == Some(crate::web_renderer::DebugFail::Lost) {
                            destroy_later(&rs.device, 1000, "?debug-webgpu-fail=lost");
                        }
                    }
                    // `?debug-gpu-error`: a texture over the limit, a validation error on
                    // purpose (the handler's test, as `?debug-panic` the panic hook's);
                    // `?debug-webgpu-fail` the same on WebGPU only, the fallback's test
                    if debug_gpu_error {
                        over_limit_texture(&rs.device, limit, "?debug-gpu-error");
                    } else if webgpu && debug_fail == Some(crate::web_renderer::DebugFail::Error) {
                        over_limit_texture(&rs.device, limit, "?debug-webgpu-fail");
                    }
                }
                // always dark (task-127), as natively
                cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
                // the app's fonts only, as natively: eframe's fallback draws a glyph the fonts
                // lack on a 2D canvas and reads it back (getImageData), which Chrome warns about
                cc.egui_ctx.set_glyph_rasterizers(Vec::new());
                CTX.with_borrow_mut(|c| *c = Some(cc.egui_ctx.clone()));
                let mut app = crate::app::App::with_link(crate::model::Panel::new(), link, None);
                app.samples = samples;
                app.menu = true;
                app.enable_logo_anim();
                app.settings = settings;
                app.web_debug_panic = debug_panic;
                app.web_debug_audio = debug_audio;
                app.web_nav.initial = initial_link;
                app.web_nav.initial_radio = initial_radio;
                app.action(|app| app.start(None));
                Ok(Box::new(app))
            }),
        )
        .await;
    if let Err(e) = started {
        let e = js_text(e);
        // eframe could not start on a WebGPU adapter (its device, its surface): WebGL2
        // (task-374); the page's start error box when the adapter was WebGL2's (WebGPU had
        // none), when none was found, or once WebGL2 fails too
        if crate::web_renderer::start_falls_back(webgl_only, WEBGPU.get(), AUTO_FALLBACK.get()) {
            let reason = format!("The renderer did not start: {e}");
            show_switching_box(&reason);
            use_webgl(&reason);
            return Ok(());
        }
        return Err(JsValue::from_str(&crate::web_renderer::start_error(&e)));
    }
    RUNNER.with_borrow_mut(|r| *r = Some(runner));
    Ok(())
}

#[cfg(feature = "app")]
/// Destroys `device` after `ms` (the debug switches' lost device: its `Destroyed` reason then
/// shows the box or falls back).
fn destroy_later(device: &eframe::wgpu::Device, ms: i32, switch: &'static str) {
    let device = device.clone();
    let destroy = Closure::once_into_js(move || {
        web_sys::console::warn_1(&format!("OpenRB-338: {switch}: destroying the device").into());
        DEBUG_DESTROYED.set(true);
        device.destroy();
    });
    if let Some(w) = window() {
        let _ =
            w.set_timeout_with_callback_and_timeout_and_arguments_0(destroy.unchecked_ref(), ms);
    }
}

#[cfg(feature = "app")]
/// Makes a texture one pixel over the device's `limit`, a validation error on purpose (the
/// debug switches' uncaptured error).
fn over_limit_texture(device: &eframe::wgpu::Device, limit: u32, switch: &'static str) {
    let _ = device.create_texture(&eframe::wgpu::TextureDescriptor {
        label: Some(switch),
        size: eframe::wgpu::Extent3d {
            width: limit.saturating_add(1),
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: eframe::wgpu::TextureDimension::D2,
        format: eframe::wgpu::TextureFormat::Rgba8Unorm,
        usage: eframe::wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
}

// ---- the app's side --------------------------------------------------------------------------

impl crate::app::App {
    /// The web's part of a frame: what the pickers gave and what was dropped onto the page, the
    /// title and the unload question.
    pub fn web_frame(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.web_debug_panic) {
            panic!("?debug-panic: a deliberate panic");
        }
        if !LOADED.get() {
            // the loading screen covers the page until every part of the first complete
            // frame is rasterized (the first frame draws none, `App::track_resize`)
            let pending = crate::app::pending_parts(ctx);
            let done = crate::app::RASTERIZED.with(|n| n.get());
            if self.shown >= 2 && pending == 0 && done > 0 {
                loaded();
            } else {
                let all = done + pending;
                loading(
                    "Drawing the panel",
                    (all > 0).then(|| done as f64 / all as f64),
                );
            }
        }
        for p in take_picked() {
            self.web_picked(p);
        }
        // a browser reads a dropped file only asynchronously: it arrives as `Picked::Dropped`
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            wasm_bindgen_futures::spawn_local(async move {
                let name = f
                    .path()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                picked(match f.bytes_async().await {
                    Ok(b) => Picked::Dropped(name, b),
                    Err(e) => Picked::Error(format!("{name}: cannot read: {e}")),
                });
            });
        }
        #[cfg(feature = "app")]
        renderer_frame(ctx);
        set_title(&self.page_title_text());
        self.web_nav_frame();
        self.web_radio_frame();
        set_unsaved(self.doc.modified);
        self.web_audio_frame();
        if let Some(link) = &mut self.link {
            let p = link.player();
            let unapplied = p.unapplied();
            let s = *p.snapshot();
            let text = format!(
                concat!(
                    "\"frames\":{},\"tick\":{},\"playing\":{},\"generation\":{},",
                    "\"unapplied\":{},\"modified\":{},\"kit\":{:?},\"status\":{:?},",
                    "\"errors\":{}"
                ),
                s.frames,
                s.tick,
                s.playing,
                s.generation,
                unapplied,
                self.doc.modified,
                format!("{:?}", self.doc.kit),
                self.status.clone().unwrap_or_default(),
                self.errors.len()
            );
            STATE.with_borrow_mut(|t| *t = text);
        }
    }

    /// The audio's part of a frame (task-329, docs/web.md section 4): a rebuilt audio context
    /// and worklet get the open song, its mod and its position and play state again
    /// ([`App::web_restore_audio`]); a song nobody hears any more (the output broke, the page
    /// was unloaded) shows stopped at once; the Media Session's play and stop drive the player; the
    /// screen wake lock and the Media Session's state follow what is heard; with `?debug-audio`
    /// the status line shows the context's state and the recovery's events.
    fn web_audio_frame(&mut self) {
        use orb_player::web::media::{self, MediaAction};
        let why = OUTPUT.with_borrow_mut(|o| o.as_mut().and_then(|o| o.poll_recovery()));
        if let Some(why) = why {
            self.web_restore_audio(why);
        }
        let (stopped, audible) = OUTPUT.with_borrow(|o| {
            o.as_ref()
                .map_or((false, false), |o| (o.take_stopped(), o.audible()))
        });
        let action = media::take_action();
        let name = self.doc.name();
        if let Some(link) = &mut self.link {
            if stopped {
                // nothing is heard: the snapshot shows the song stopped now, not when the next
                // Play's new worklet takes the Stop (the iPhone round 1: the panel showed it
                // playing until a tap)
                link.forward(&mut self.panel);
                link.player().stop_offline();
                repaint();
            }
            match action {
                Some(MediaAction::Play) => link.send([orb_player::Command::Play]),
                // the handler closed the context, as an unload does: `stopped` stopped it
                Some(MediaAction::Stop) => {}
                None => {}
            }
            let playing = audible && link.player().snapshot().playing;
            orb_player::web::wake::set_playing(playing);
            media::set(&name, playing);
        }
        if self.web_debug_audio {
            let line = OUTPUT.with_borrow(|o| {
                o.as_ref().map(|o| {
                    let (state, rebuilding, events) = o.recovery_state();
                    format!(
                        "audio {}{} | wake {} | {}",
                        state.as_str(),
                        if rebuilding { ", rebuilding" } else { "" },
                        orb_player::web::wake::last(),
                        events.last().map_or("", String::as_str)
                    )
                })
            });
            self.status = line;
        }
    }

    /// Gives a rebuilt audio worklet the open song: the song as Save writes it (the panel's
    /// edits and the recorded tracks with it), with its kit, then the position and play state
    /// the old worklet had, and a Play or Stop it did not take ([`Port::reconnect`]). The
    /// document is not touched: the song stays as open as it was.
    ///
    /// [`Port::reconnect`]: crate::link::Port::reconnect
    fn web_restore_audio(&mut self, why: &str) {
        web_sys::console::log_1(&format!("OpenRB-338: audio restarted: {why}").into());
        // The new context and worklet are swapped in already (`poll_recovery`). The song is built
        // before the reconnect: a song that does not convert or load is not reconnected (the
        // player keeps its old transport, whose port is gone), and the output is marked broken,
        // so the song shows stopped at the next frame and the next tap rebuilds and tries again
        let song = self.song_for_save().and_then(|s| {
            orb_engine::load::convert(&s).map_err(|e| format!("cannot load the song: {e:?}"))
        });
        let transport = OUTPUT.with_borrow(|o| o.as_ref().map(|o| o.transport()));
        let (Some(link), Some(transport)) = (&mut self.link, transport) else {
            return;
        };
        let engine = match song.map(|s| link.rebuild_song(&s)) {
            Ok(Ok(e)) => e,
            failed => {
                OUTPUT.with_borrow(|o| {
                    if let Some(o) = o {
                        o.restore_failed();
                    }
                });
                return match failed {
                    Err(e) => self.fail(format!("The audio could not restart: {e}")),
                    _ => self.fail(orb_engine::frame::LoadRefused::ALERT),
                };
            }
        };
        let kit = link.kit();
        let Some(then) = link.player().reconnect(Box::new(transport), kit) else {
            return;
        };
        link.reload(engine, &mut self.panel);
        link.send(then);
        // the new worklet has no waiting song: radio mode sends it again (task-354)
        link.clear_next();
        self.web_radio.queued = None;
        self.web_radio.queue_for = 0;
        self.status = Some(format!("Audio restarted ({why})"));
    }

    /// Opens the song at `path` (picked, dropped or of the song collection); a song of the
    /// collection is downloaded first, and when its mod is not read yet (a mod of the picked
    /// mods folder or of the mod collection), the mod is read first (`web_load_then`).
    /// The unsaved-changes prompt comes first, as natively, so a cancel downloads nothing.
    pub fn web_open_song(&mut self, path: &Path) {
        if self.asks_to_save() {
            self.prompt = Some(crate::menu::Then::Open(path.to_path_buf()));
        } else {
            self.web_fetch_and_open(path);
        }
    }

    /// Opens the song at `path` without asking (the prompt was answered, or there are no
    /// unsaved changes): a song of the collection is downloaded first, then its mod when it is
    /// not read yet, each a frame later (`Picked::OpenNow`).
    pub fn web_fetch_and_open(&mut self, path: &Path) {
        if orb_cli::fs::is_lazy(path) {
            self.web_load_then(path.to_path_buf(), Picked::OpenNow(path.to_path_buf()));
            return;
        }
        let lazy = crate::session::open_song(path)
            .ok()
            .filter(|o| o.engine.mod_name != orb_cli::mods::STANDARD)
            .and_then(|o| self.resolve_mod_file(&o.engine.mod_name).ok().flatten())
            .filter(|m| orb_cli::fs::is_lazy(m));
        match lazy {
            Some(m) => self.web_load_then(m, Picked::OpenNow(path.to_path_buf())),
            None => self.open_now(path),
        }
    }

    /// Reads the lazy file `path` into the memory file system, then acts on `then` (a frame
    /// later: the browser reads files asynchronously): a mod of the picked mods folder from the
    /// computer, a file of a collection from its server ([`fetch_into`], with the download
    /// dialog).
    pub fn web_load_then(&mut self, path: PathBuf, then: Picked) {
        let f = match LAZY.with_borrow(|l| l.get(&path).cloned()) {
            Some(Source::Picked(f)) => f,
            Some(Source::Remote(file)) => {
                fetch_into(path, file, then);
                return;
            }
            None => {
                self.fail(format!("{}: the picked file is gone", file_name(&path)));
                return;
            }
        };
        self.status = Some(format!("Reading {} ...", file_name(&path)));
        wasm_bindgen_futures::spawn_local(async move {
            let read = bytes_of(&f).await.and_then(|b| {
                orb_cli::fs::write(&path, &b).map_err(|e| format!("{}: {e}", path.display()))
            });
            match read {
                Ok(()) => {
                    LAZY.with_borrow_mut(|l| l.remove(&path));
                    picked(then);
                }
                Err(e) => picked(Picked::Error(e)),
            }
        });
    }

    /// Acts on a picker's files.
    pub fn web_picked(&mut self, p: Picked) {
        // the "Reading NAME ..." of `web_load_then` is over
        if self
            .status
            .as_deref()
            .is_some_and(|s| s.starts_with("Reading "))
        {
            self.status = None;
        }
        match p {
            Picked::Song(path) => self.web_open_song(&path),
            Picked::OpenNow(path) => self.web_fetch_and_open(&path),
            Picked::Demo(path) => self.web_demo_of(&path),
            Picked::LinkMod(path) => self.web_link_mod(&path),
            Picked::Popstate(link, n) => self.web_popstate(link, n),
            Picked::Command(cmd) => self.command(cmd),
            Picked::Status(s) => self.status = Some(s),
            Picked::Collection(r) => self.web_collection_read(r),
            Picked::Mod(path) => match crate::browser::ModStatus::of(&path) {
                crate::browser::ModStatus::Ready => self.use_kit(orb_cli::mods::Kit::Mod(path)),
                crate::browser::ModStatus::NeedsRecrypt => self.fail(format!(
                    "{}: not recrypted. Run `orb mod recrypt --rb20ful RB20FUL.DAT FILE -o \
                     OUT.rbm` once and choose OUT.rbm.",
                    file_name(&path)
                )),
                crate::browser::ModStatus::Invalid(e) => {
                    self.fail(format!("{}: {e}", file_name(&path)))
                }
            },
            Picked::ModsFolder(dir, n) => {
                self.use_mods_folder(&dir);
                self.status = Some(format!(
                    "Mods folder {}: {n} mod file{} (for this session)",
                    file_name(&dir),
                    if n == 1 { "" } else { "s" }
                ));
            }
            Picked::Dropped(name, bytes) => self.web_dropped(&name, &bytes),
            Picked::SaveTo(SaveFor::Song, t) => self.web_save_to(t),
            Picked::SaveTo(SaveFor::Export, t) => self.web_export_to(t),
            Picked::SaveCancelled(what) => self.web_save_cancelled(what),
            Picked::Written(what, name, how, r) => self.web_written(what, &name, how, r),
            Picked::Error(e) => self.fail(e),
        }
    }

    /// A file dropped onto the page: a song opens; a mod joins the Mods folder (the picked one,
    /// else `/Mods/Dropped`), which is then read again.
    pub fn web_dropped(&mut self, name: &str, bytes: &[u8]) {
        let ext = Path::new(name)
            .extension()
            .map(|x| x.to_string_lossy().to_ascii_lowercase());
        match ext.as_deref() {
            Some("rbs") => {
                let path = Path::new(SONGS_DIR).join(safe_name(name));
                match orb_cli::fs::write(&path, bytes) {
                    Ok(()) => self.web_open_song(&path),
                    Err(e) => self.fail(format!("{name}: {e}")),
                }
            }
            Some("rbm") => {
                let dir = self
                    .settings
                    .mods_dir
                    .clone()
                    .filter(|d| d.starts_with(MODS_DIR) && orb_cli::fs::is_dir(d))
                    .unwrap_or_else(|| Path::new(MODS_DIR).join("Dropped"));
                if let Err(e) = orb_cli::fs::write(&dir.join(safe_name(name)), bytes) {
                    self.fail(format!("{name}: {e}"));
                    return;
                }
                if self.settings.mods_dir.as_deref() != Some(dir.as_path()) {
                    self.settings.set_mods_dir(Some(dir.clone()));
                    if let Err(e) = self.settings.save() {
                        self.fail(e);
                    }
                }
                self.refresh_mods();
                self.status = Some(format!(
                    "{name} added to the Mods folder {} (for this session)",
                    file_name(&dir)
                ));
            }
            _ => self.fail(format!(
                "{name}: only songs (.rbs) and mods (.rbm) can be dropped here"
            )),
        }
    }
}

// ---- the collections (task-174) --------------------------------------------------------------

/// The mod collection's folder in memory: the Mods folder of a page load.
pub const COLLECTION_MODS: &str = crate::collection::MODS_FOLDER;
/// The song collection's folder in memory: where File > Open from Collection... starts.
pub const COLLECTION_SONGS: &str = crate::collection::SONGS_FOLDER;
use crate::collection::INDEX_URL;
/// The page's download cache (the Cache API), keyed by a file's SHA-256.
const CACHE_NAME: &str = "orb-collection";

/// Where the collection index is.
#[derive(Clone, Debug)]
enum CollectionState {
    Loading,
    /// Read: the numbers of songs and mods entered.
    Ready(usize, usize),
    Failed(String),
}

/// A download of a collection file: what the download dialog shows.
#[derive(Clone, Debug)]
struct Download {
    /// Its number: a result of a download that was cancelled or replaced is dropped.
    serial: u64,
    name: String,
    done: u64,
    total: u64,
    /// Why it failed: the dialog shows it until it is closed.
    error: Option<String>,
    abort: Option<web_sys::AbortController>,
}

thread_local! {
    static COLLECTION: RefCell<CollectionState> = const { RefCell::new(CollectionState::Loading) };
    static DOWNLOAD: RefCell<Option<Download>> = const { RefCell::new(None) };
    /// The collection index, kept for the random song and the links (task-326).
    static INDEX: RefCell<Option<crate::collection::Index>> = const { RefCell::new(None) };
    static SERIAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// For the checks ([`state`]): files taken from the cache, files downloaded, downloads
    /// cancelled.
    static COUNTS: std::cell::Cell<(u32, u32, u32)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// The collections' part of [`state`].
fn collection_state() -> String {
    let c = COLLECTION.with_borrow(|c| match c {
        CollectionState::Loading => "\"loading\"".to_string(),
        CollectionState::Ready(s, m) => format!("{{\"songs\":{s},\"mods\":{m}}}"),
        CollectionState::Failed(e) => format!("{{\"error\":{e:?}}}"),
    });
    let d = DOWNLOAD.with_borrow(|d| match d {
        None => "null".to_string(),
        Some(d) => format!(
            "{{\"name\":{:?},\"done\":{},\"total\":{},\"error\":{}}}",
            d.name,
            d.done,
            d.total,
            d.error
                .as_ref()
                .map_or_else(|| "null".into(), |e| format!("{e:?}"))
        ),
    });
    let (hits, fetched, cancelled) = COUNTS.get();
    format!(
        concat!(
            "\"collection\":{},\"download\":{},\"cacheHits\":{},\"downloaded\":{},",
            "\"cancelled\":{}"
        ),
        c, d, hits, fetched, cancelled
    )
}

fn repaint() {
    CTX.with_borrow(|c| {
        if let Some(c) = c {
            c.request_repaint();
        }
    });
}

/// Fetches the collection index next to the page and enters its files into the memory file
/// system as lazy files (each song, each mod with its INFO name), whose bytes are downloaded
/// when used; the result arrives as [`Picked::Collection`].
fn load_index() {
    COLLECTION.with_borrow_mut(|c| *c = CollectionState::Loading);
    wasm_bindgen_futures::spawn_local(async {
        let r = async {
            let w = window().ok_or("no window")?;
            let init = web_sys::RequestInit::new();
            // the index changes with a deploy: asked again, the server answers 304 when it
            // did not
            init.set_cache(web_sys::RequestCache::NoCache);
            let resp =
                wasm_bindgen_futures::JsFuture::from(w.fetch_with_str_and_init(INDEX_URL, &init))
                    .await
                    .map_err(|e| format!("cannot download {INDEX_URL}: {}", js_text(e)))?;
            let resp: web_sys::Response = resp.dyn_into().map_err(|_| "not a response")?;
            if !resp.ok() {
                return Err(format!("{INDEX_URL}: HTTP {}", resp.status()));
            }
            let text = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(js_text)?)
                .await
                .map_err(js_text)?
                .as_string()
                .unwrap_or_default();
            let index =
                crate::collection::Index::parse(&text).map_err(|e| format!("{INDEX_URL}: {e}"))?;
            let n = enter_index(&index);
            INDEX.with_borrow_mut(|i| *i = Some(index));
            Ok::<_, String>(n)
        }
        .await;
        COLLECTION.with_borrow_mut(|c| {
            *c = match &r {
                Ok((s, m)) => CollectionState::Ready(*s, *m),
                Err(e) => CollectionState::Failed(e.clone()),
            }
        });
        if let Err(e) = &r {
            web_sys::console::warn_1(&format!("OpenRB-338: the collections: {e}").into());
        }
        picked(Picked::Collection(r));
    });
}

/// Enters the files of `index` (those it has a hash of) as lazy files; the numbers of songs
/// and mods entered.
fn enter_index(index: &crate::collection::Index) -> (usize, usize) {
    let mut n = (0, 0);
    LAZY.with_borrow_mut(|l| {
        for s in &index.songs {
            if let (Some(size), Some(_)) = (s.file.size, s.file.sha256) {
                let p = s.file.mem_path();
                orb_cli::fs::insert_lazy(&p, size, None);
                l.insert(p, Source::Remote(s.file.clone()));
                n.0 += 1;
            }
        }
        for m in &index.mods {
            if let (Some(size), Some(_)) = (m.file.size, m.file.sha256) {
                let p = m.file.mem_path();
                // the INFO name is what the Mods menu and the lookup need; the rest of the INFO
                // is read with the mod
                let info = m.name.clone().map(|name| rbm::Info {
                    text: String::new(),
                    ftp: String::new(),
                    web: String::new(),
                    name,
                    version: None,
                });
                orb_cli::fs::insert_lazy(&p, size, info);
                l.insert(p, Source::Remote(m.file.clone()));
                n.1 += 1;
            }
        }
    });
    n
}

/// The browser's download cache, if it has one (the Cache API: secure contexts only).
async fn open_cache() -> Option<JsValue> {
    let caches = js_sys::Reflect::get(&window()?.into(), &"caches".into()).ok()?;
    if caches.is_undefined() || caches.is_null() {
        return None;
    }
    call_await(&caches, "open", &js_sys::Array::of1(&CACHE_NAME.into()))
        .await
        .ok()
}

/// The download of `serial` is still the one shown.
fn current(serial: u64) -> bool {
    // serial 0: a download with no dialog (the song picked ahead, task-347)
    serial == 0 || DOWNLOAD.with_borrow(|d| d.as_ref().is_some_and(|d| d.serial == serial))
}

fn progress(serial: u64, done: u64) {
    DOWNLOAD.with_borrow_mut(|d| {
        if let Some(d) = d.as_mut().filter(|d| d.serial == serial) {
            d.done = done;
        }
    });
    repaint();
}

/// The bytes of the collection file `file`: from the cache when it holds them (checked again),
/// else downloaded from the file's raw URL, checked against the index and put into the cache.
/// The download's progress goes to the dialog; an error says what went wrong.
async fn fetch_file(file: &crate::collection::File, serial: u64) -> Result<Vec<u8>, String> {
    let name = file.name().to_string();
    let key = file
        .key()
        .map(|k| format!("orb-cache/sha256/{k}"))
        .ok_or_else(|| format!("{name}: the collection index has no hash of it"))?;
    let cache = open_cache().await;
    if let Some(c) = &cache
        && let Ok(r) = call_await(c, "match", &js_sys::Array::of1(&key.clone().into())).await
        && let Ok(r) = r.dyn_into::<web_sys::Response>()
        && let Ok(p) = r.array_buffer()
        && let Ok(buf) = wasm_bindgen_futures::JsFuture::from(p).await
    {
        let bytes = js_sys::Uint8Array::new(&buf).to_vec();
        if file.check(&bytes).is_ok() {
            COUNTS.set({
                let (h, f, c) = COUNTS.get();
                (h + 1, f, c)
            });
            // a hit is a use (the least recently used are evicted first)
            let evicted = lru(|l| l.admit(&key, bytes.len() as u64, crate::collection::CACHE_CAP));
            evict(c, evicted.unwrap_or_default()).await;
            return Ok(bytes);
        }
        lru(|l| l.forget(&key));
        let _ = call_await(c, "delete", &js_sys::Array::of1(&key.clone().into())).await;
    }
    let url = file
        .url()
        .ok_or_else(|| format!("{name}: the collection index has no commit to download from"))?;
    let w = window().ok_or("no window")?;
    let ctrl = web_sys::AbortController::new().map_err(js_text)?;
    DOWNLOAD.with_borrow_mut(|d| {
        if let Some(d) = d.as_mut().filter(|d| d.serial == serial) {
            d.abort = Some(ctrl.clone());
        }
    });
    let init = web_sys::RequestInit::new();
    init.set_signal(Some(&ctrl.signal()));
    let failed = |e: JsValue| {
        let offline = !w.navigator().on_line();
        format!(
            "{name}: the download failed{}: {}",
            if offline {
                " (the browser is offline)"
            } else {
                " (no connection to the server?)"
            },
            js_text(e)
        )
    };
    let resp = wasm_bindgen_futures::JsFuture::from(w.fetch_with_str_and_init(&url, &init))
        .await
        .map_err(failed)?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| "not a response")?;
    if !resp.ok() {
        return Err(match resp.status() {
            404 => format!(
                "{name}: the server has no such file (HTTP 404). The collection may have changed \
                 since this page was built: reload the page."
            ),
            s => format!(
                "{name}: the server answered HTTP {s} {}",
                resp.status_text()
            ),
        });
    }
    let mut bytes = Vec::with_capacity(file.size.unwrap_or(0) as usize);
    match resp.body() {
        Some(body) => {
            let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
            loop {
                let chunk = wasm_bindgen_futures::JsFuture::from(reader.read())
                    .await
                    .map_err(failed)?;
                let done = js_sys::Reflect::get(&chunk, &"done".into())
                    .ok()
                    .is_some_and(|d| d.is_truthy());
                if done {
                    break;
                }
                if let Ok(v) = js_sys::Reflect::get(&chunk, &"value".into()) {
                    bytes.extend(js_sys::Uint8Array::new(&v).to_vec());
                }
                if !current(serial) {
                    return Err(format!("{name}: cancelled"));
                }
                progress(serial, bytes.len() as u64);
            }
        }
        None => {
            let buf = wasm_bindgen_futures::JsFuture::from(resp.array_buffer().map_err(js_text)?)
                .await
                .map_err(failed)?;
            bytes = js_sys::Uint8Array::new(&buf).to_vec();
        }
    }
    file.check(&bytes)?;
    COUNTS.set({
        let (h, f, c) = COUNTS.get();
        (h, f + 1, c)
    });
    // stored within the cap, the least recently used evicted first; a file larger than the cap
    // is not stored. A failed write (the quota) is like any cache failure: the file opens from
    // memory, with no error shown
    if let Some(c) = &cache
        && let Some(evicted) =
            lru(|l| l.admit(&key, bytes.len() as u64, crate::collection::CACHE_CAP))
    {
        evict(c, evicted).await;
        let Ok(r) = web_sys::Response::new_with_opt_u8_array(Some(&mut bytes.clone())) else {
            lru(|l| l.forget(&key));
            return Ok(bytes);
        };
        let args = js_sys::Array::of2(&key.clone().into(), &r);
        if let Err(e) = call_await(c, "put", &args).await {
            web_sys::console::warn_1(&e);
            lru(|l| l.forget(&key));
        }
    }
    Ok(bytes)
}

/// The `localStorage` key of the download cache's record ([`crate::collection::CacheLru`]).
const LRU_KEY: &str = "/OpenRB-338/cache-lru.json";

/// Runs `f` on the download cache's record, read from and written back to `localStorage` (no
/// await between, so two downloads never interleave on it).
fn lru<T>(f: impl FnOnce(&mut crate::collection::CacheLru) -> T) -> T {
    let mut l = crate::collection::CacheLru::parse(&storage_get(LRU_KEY).unwrap_or_default());
    let r = f(&mut l);
    if let Err(e) = storage_set(LRU_KEY, &l.to_text()) {
        web_sys::console::warn_1(&format!("OpenRB-338: the cache record: {e}").into());
    }
    r
}

/// Deletes the `keys` from the cache `c`.
async fn evict(c: &JsValue, keys: Vec<String>) {
    for k in keys {
        let _ = call_await(c, "delete", &js_sys::Array::of1(&k.into())).await;
    }
}

/// Downloads the collection file `file` into the memory file system at `path`, with the
/// download dialog ([`App::web_download_ui`]), then acts on `then`. A download that runs is
/// replaced. A failure stays in the dialog until it is closed; nothing else changes (the song
/// that plays plays on).
fn fetch_into(path: PathBuf, file: crate::collection::File, then: Picked) {
    cancel_download(false);
    let serial = SERIAL.get() + 1;
    SERIAL.set(serial);
    DOWNLOAD.with_borrow_mut(|d| {
        *d = Some(Download {
            serial,
            name: file.name().to_string(),
            done: 0,
            total: file.size.unwrap_or(0),
            error: None,
            abort: None,
        })
    });
    repaint();
    wasm_bindgen_futures::spawn_local(async move {
        let r = fetch_file(&file, serial).await;
        if !current(serial) {
            // cancelled or replaced: the result is dropped
            return;
        }
        match r.and_then(|b| {
            orb_cli::fs::write(&path, &b).map_err(|e| format!("{}: {e}", path.display()))
        }) {
            Ok(()) => {
                LAZY.with_borrow_mut(|l| l.remove(&path));
                DOWNLOAD.with_borrow_mut(|d| *d = None);
                picked(then);
            }
            Err(e) => {
                DOWNLOAD.with_borrow_mut(|d| {
                    if let Some(d) = d.as_mut() {
                        d.error = Some(e);
                        d.abort = None;
                    }
                });
                repaint();
            }
        }
    });
}

/// Stops the download that runs, if any, and closes its dialog; `by_user`: the status line
/// says so.
fn cancel_download(by_user: bool) {
    let Some(d) = DOWNLOAD.with_borrow_mut(|d| d.take()) else {
        return;
    };
    if let Some(a) = &d.abort {
        a.abort();
    }
    if by_user && d.error.is_none() {
        COUNTS.set({
            let (h, f, c) = COUNTS.get();
            (h, f, c + 1)
        });
        picked(Picked::Status(format!(
            "The download of {} was cancelled",
            d.name
        )));
    }
}

/// Whether the download dialog is shown (the panel takes no input meanwhile).
pub fn download_shown() -> bool {
    DOWNLOAD.with_borrow(|d| d.is_some())
}

impl crate::app::App {
    /// The collection index was read (or not): the Mods menu lists the mod collection when it
    /// is the Mods folder.
    fn web_collection_read(&mut self, r: Result<(usize, usize), String>) {
        if r.is_ok() && self.settings.mods_dir.as_deref() == Some(Path::new(COLLECTION_MODS)) {
            self.refresh_mods();
        }
        // the page's link (`?song=`, `?mod=`) opens now that the index is here
        let radio = std::mem::take(&mut self.web_nav.initial_radio);
        if let Some(link) = self.web_nav.initial.take() {
            self.web_nav.from = Some(HIST_N.get());
            // (the start's own document is not the link's: the address stays until it opens)
            self.web_nav.seen = self.doc_serial;
            match r {
                Ok(_) => {
                    self.web_open_link(link);
                    if radio {
                        self.web_radio_from_link(false);
                    }
                }
                Err(e) => self.fail(format!(
                    "The link cannot be opened, the collection is not available: {e}"
                )),
            }
        } else if radio {
            match r {
                Ok(_) => self.web_radio_from_link(true),
                Err(e) => self.fail(format!(
                    "Radio Mode cannot start, the collection is not available: {e}"
                )),
            }
        }
    }

    /// Opens what a link names, through the normal open path (the unsaved-changes prompt first
    /// for a song): a song of the collection (with `mod`, that mod of the collection once the
    /// song is open), or, with no song, the demo song of a mod of the collection (the mod is
    /// downloaded first). A path the index does not list, a file it could not read, or a mod
    /// with no demo song shows a message and changes nothing else.
    pub fn web_open_link(&mut self, link: crate::collection::Link) {
        type Found = Result<(Option<PathBuf>, Option<PathBuf>), String>;
        let found: Found = INDEX.with_borrow(|i| {
            let Some(i) = i else {
                return Err("The collection index is not available".to_string());
            };
            let song = match &link.song {
                None => None,
                Some(p) => match i.song(p) {
                    None => {
                        return Err(format!(
                            "The link names a song that is not in the collection: {p}"
                        ));
                    }
                    Some(s) => match &s.error {
                        Some(e) => {
                            return Err(format!(
                                "{}: the song cannot be opened: {e}",
                                s.file.name()
                            ));
                        }
                        None => Some(s.file.mem_path()),
                    },
                },
            };
            let md = match &link.mod_ {
                None => None,
                Some(p) => match i.mod_at(p) {
                    None => {
                        return Err(format!(
                            "The link names a mod that is not in the collection: {p}"
                        ));
                    }
                    Some(m) => match &m.error {
                        Some(e) => {
                            return Err(format!("{}: the mod cannot be read: {e}", m.file.name()));
                        }
                        None => Some(m.file.mem_path()),
                    },
                },
            };
            Ok((song, md))
        });
        match found {
            Err(e) => self.fail(e),
            Ok((Some(song), md)) => {
                self.web_nav.pending_mod = md.map(|m| (song.clone(), m));
                self.web_open_song(&song);
            }
            Ok((None, Some(path))) => {
                if orb_cli::fs::is_lazy(&path) {
                    self.web_load_then(path.clone(), Picked::Demo(path));
                } else {
                    self.web_demo_of(&path);
                }
            }
            Ok((None, None)) => {}
        }
    }

    /// The mod of a link's song (`?song=&mod=`) is read: it becomes the song's mod, and the
    /// song stays unmodified (the link, not an edit, chose it).
    pub fn web_link_mod(&mut self, path: &Path) {
        use orb_cli::mods::Kit;
        self.use_kit(Kit::Mod(path.to_path_buf()));
        if self.doc.kit == Kit::Mod(path.to_path_buf()) {
            self.doc.modified = false;
        }
    }

    /// The link of the open document (`None` for a local file, New, a drop): a collection song,
    /// with `mod` when its mod is a collection mod other than the one the song resolves to by
    /// itself (the first of the index's `mod_variants`; a mod of the computer, or the built-in
    /// kit where the song resolves to a mod, cannot be named by a link); or a collection mod's
    /// demo song.
    fn web_doc_link(&self) -> Option<crate::collection::Link> {
        use crate::collection::Link;
        if let Some(m) = &self.web_nav.demo {
            return Some(Link {
                song: None,
                mod_: Some(Link::mod_of_mem_path(m)?),
            });
        }
        let song = Link::song_of_mem_path(self.doc.path.as_deref()?)?;
        let mod_ = match &self.doc.kit {
            orb_cli::mods::Kit::Mod(p) => Link::mod_of_mem_path(p).filter(|m| {
                INDEX.with_borrow(|i| {
                    let default = i
                        .as_ref()
                        .and_then(|i| i.song(&song).and_then(|s| i.default_mod(s)));
                    default.map(|d| d.file.path.as_str()) != Some(m.as_str())
                })
            }),
            orb_cli::mods::Kit::Standard => None,
        };
        Some(Link {
            song: Some(song),
            mod_,
        })
    }

    /// Opens the demo song of the mod file `path` (read): the unsaved-changes prompt first,
    /// as Mods > Demo Song does.
    pub fn web_demo_of(&mut self, path: &Path) {
        if !crate::session::mod_has_demo(path) {
            self.fail(format!("{}: this mod has no demo song", file_name(path)));
        } else if self.asks_to_save() {
            self.prompt = Some(crate::menu::Then::Demo(path.to_path_buf()));
        } else {
            self.open_demo_now(path);
        }
    }

    /// File > Open Random from Collection (task-326): a song chosen uniformly among those
    /// the index says can open (no read error, a mod that resolves: the built-in kit, one of
    /// the collection, or, with a mods folder of the computer in use, one that folder has),
    /// not the open song, opened as the browser's choice is.
    pub fn web_open_random(&mut self) -> bool {
        match self.web_random_pick() {
            Some(p) => {
                self.web_open_song(&p);
                true
            }
            None => false,
        }
    }

    /// The memory path of the random song ([`web_open_random`]); none, with the reason in the
    /// status line or the error box, when the index is not ready or no song can open.
    fn web_random_pick(&mut self) -> Option<PathBuf> {
        match COLLECTION.with_borrow(|c| c.clone()) {
            CollectionState::Ready(..) => {}
            CollectionState::Loading => {
                self.status =
                    Some("The collection index is still loading; try again in a moment".into());
                return None;
            }
            CollectionState::Failed(e) => {
                self.fail(format!("The collection is not available: {e}"));
                load_index();
                return None;
            }
        }
        let current = self
            .doc
            .path
            .as_deref()
            .and_then(crate::collection::Link::song_of_mem_path);
        let local = !crate::collection::is_mods_folder(self.settings.mods_dir.as_deref());
        let mut memo = std::collections::HashMap::<String, bool>::new();
        let mut lookup = |name: &str| {
            *memo
                .entry(name.to_string())
                .or_insert_with(|| self.resolve_mod_file(name).is_ok_and(|m| m.is_some()))
        };
        let r = js_sys::Math::random();
        let path = INDEX.with_borrow(|i| {
            let local: Option<&mut dyn FnMut(&str) -> bool> =
                if local { Some(&mut lookup) } else { None };
            i.as_ref()?
                .random_song(local, current.as_deref(), r)
                .map(|s| s.file.mem_path())
        });
        if path.is_none() {
            self.status = Some("No song of the collection can be opened".into());
        }
        path
    }

    /// Options > Radio Mode: turning it on opens a random song as File > Open Random from
    /// Collection does (the unsaved-changes prompt first; a Cancel leaves radio mode off) and
    /// plays it; turning it off only stops the picking.
    pub fn web_toggle_radio(&mut self) {
        if self.web_radio.on {
            // the waiting song goes with it, and the ids go on (a dropped id is never reused)
            if let Some(link) = &mut self.link {
                link.clear_next();
            }
            self.web_radio = Radio {
                seen: self.doc_serial,
                queued_id: self.web_radio.queued_id,
                ..Radio::default()
            };
            return;
        }
        if self.web_open_random() {
            let now = js_sys::Date::now();
            let r = &mut self.web_radio;
            r.on = true;
            r.seen = self.doc_serial;
            r.play_due = true;
            r.picked = Some((self.doc_serial, now));
            r.arming = self.prompt.is_some().then_some(self.doc_serial);
        }
    }

    /// A link with `radio=true` (task-338): radio mode is on with the link's song (already being
    /// opened), or with a random pick when `random` (the link names no song). The audio waits
    /// for a tap, so the status line says so.
    fn web_radio_from_link(&mut self, random: bool) {
        if random {
            self.web_toggle_radio();
        } else {
            let r = &mut self.web_radio;
            r.on = true;
            r.seen = self.doc_serial;
            r.play_due = true;
            r.picked = Some((self.doc_serial, js_sys::Date::now()));
        }
        self.web_radio.hint = self.web_radio.on;
    }

    /// The prompt of the turn-on's open was cancelled: radio mode stays off.
    pub(crate) fn web_radio_cancelled(&mut self) {
        if self.web_radio.arming.take().is_some() {
            self.web_radio = Radio {
                seen: self.doc_serial,
                queued_id: self.web_radio.queued_id,
                ..Radio::default()
            };
        } else {
            // a skip's prompt: radio mode stays on and waits for the next loop end
            self.web_radio.picked = None;
            self.web_radio.play_due = false;
        }
    }

    /// The menu bar's skip button ("Next song"): the next random song now, as a loop-end switch
    /// picks it, except that a modified song asks the unsaved-changes prompt first (a Cancel
    /// keeps the song and radio mode).
    pub fn web_radio_next(&mut self) {
        if !self.web_radio.on {
            return;
        }
        if let Some(p) = self.web_radio_pick() {
            self.web_radio.picked = Some((self.doc_serial, js_sys::Date::now()));
            self.web_radio.play_due = true;
            self.web_open_song(&p);
        }
    }

    /// The song radio mode opens next: the one picked ahead (unless its download failed or it
    /// is the open song), else a random one now.
    fn web_radio_pick(&mut self) -> Option<PathBuf> {
        if let Some(p) = self.web_radio.next.take() {
            let failed = PREFETCH.with_borrow(|a| {
                a.as_ref()
                    .is_some_and(|(q, st)| *q == p && *st == Ahead::Failed)
            });
            if !failed && self.doc.path.as_deref() != Some(p.as_path()) {
                return Some(p);
            }
        }
        self.web_random_pick()
    }

    /// Picks the next random song while this one plays and downloads it and its mod, into the
    /// cache and the memory file system, as an open would (task-347). One try per document.
    fn web_radio_prefetch(&mut self) {
        if !matches!(
            COLLECTION.with_borrow(|c| c.clone()),
            CollectionState::Ready(..)
        ) {
            return;
        }
        self.web_radio.prefetch_for = self.doc_serial;
        let Some(path) = self.web_random_pick() else {
            return;
        };
        // the mod the open will use: its INFO name through the UI's one rule
        // (`resolve_mod_file`: the preferred file among those that share the name)
        let mod_name = INDEX.with_borrow(|i| {
            let i = i.as_ref()?;
            let s = i.song(&crate::collection::Link::song_of_mem_path(&path)?)?;
            s.mod_name.clone()
        });
        let mut paths = vec![path.clone()];
        if let Some(n) = mod_name.filter(|n| n != orb_cli::mods::STANDARD)
            && let Ok(Some(m)) = self.resolve_mod_file(&n)
        {
            paths.push(m);
        }
        let wanted: Vec<(PathBuf, crate::collection::File)> = paths
            .into_iter()
            .filter_map(|p| match LAZY.with_borrow(|l| l.get(&p).cloned()) {
                Some(Source::Remote(f)) => Some((p, f)),
                _ => None,
            })
            .collect();
        self.web_radio.next = Some(path.clone());
        PREFETCH.with_borrow_mut(|a| *a = Some((path.clone(), Ahead::Running)));
        wasm_bindgen_futures::spawn_local(async move {
            let mut ok = true;
            for (p, f) in wanted {
                let got = fetch_file(&f, 0)
                    .await
                    .and_then(|b| orb_cli::fs::write(&p, &b).map_err(|e| e.to_string()));
                if got.is_err() {
                    ok = false;
                    break;
                }
                LAZY.with_borrow_mut(|l| l.remove(&p));
            }
            PREFETCH.with_borrow_mut(|a| {
                if let Some((q, st)) = a
                    && *q == path
                {
                    *st = if ok { Ahead::Done } else { Ahead::Failed };
                }
            });
        });
    }

    /// Each frame: plays the song radio mode opened, and when the player stopped the song at its
    /// loop end opens the next random one, unless the song is modified (then it says so and keeps
    /// it); while a song plays, the next one is picked and downloaded ahead.
    fn web_radio_frame(&mut self) {
        // the player started the waiting song at the loop end (task-354): it is the open
        // document now, before anything below looks at the document
        let started = self
            .link
            .as_mut()
            .map(|l| l.player().snapshot().next_started);
        if let Some(q) = self.web_radio.queued.take_if(|q| started == Some(q.id)) {
            self.web_radio_started(q);
        }
        let now = js_sys::Date::now();
        let serial = self.doc_serial;
        let audible = OUTPUT.with_borrow(|o| o.as_ref().is_some_and(|o| o.audible()));
        // the player stops at the loop end in radio mode only (`Snapshot::stop_at_loop_end`
        // says what it does; a restarted audio player starts with it off)
        let snap = self.link.as_mut().map(|l| {
            let p = l.player();
            let s = *p.snapshot();
            if s.stop_at_loop_end != self.web_radio.on && p.unapplied() == 0 {
                let _ = p.send(orb_player::Command::StopAtLoopEnd(self.web_radio.on));
            }
            s
        });
        let r = &mut self.web_radio;
        if !r.on {
            r.ends = None;
            r.next = None;
            if r.queued.take().is_some()
                && let Some(l) = &mut self.link
            {
                l.clear_next();
            }
            return;
        }
        if r.hint {
            if audible {
                r.hint = false;
            } else if self.status.is_none() {
                self.status = Some("Radio Mode: tap anywhere to start".into());
            }
        }
        let r = &mut self.web_radio;
        if r.seen != serial {
            r.seen = serial;
            r.picked = None;
            r.arming = None;
            // any song opened while radio mode is on plays at once (Open, Open from
            // Collection..., Open Random, a drop, Back); not File > New
            if self.doc.path.is_some() {
                r.play_due = true;
            }
        } else if r.picked.is_some_and(|(_, t)| now - t > RADIO_PICK_MS) {
            // the pick did not open anything (a failed download, a prompt left open)
            r.picked = None;
            r.play_due = false;
        }
        if r.play_due && r.picked.is_none() {
            // the new song's values are in the panel: a play sent earlier would be undone by
            // the song's own commands
            let ready = self.link.as_mut().is_some_and(|l| {
                let after = l.adopts_after();
                let p = l.player();
                let s = *p.snapshot();
                p.unapplied() == 0 && !s.pending && s.frames > after
            });
            if ready {
                r.play_due = false;
                if !self
                    .link
                    .as_mut()
                    .is_some_and(|l| l.player().snapshot().playing)
                {
                    self.panel.press("transport.play", 0.0);
                }
            }
        }
        let Some(snap) = snap else { return };
        // a waiting song waits behind its own document only, and not behind an edited one
        let modified = self.asks_to_save();
        if self
            .web_radio
            .queued
            .take_if(|q| q.behind != serial || modified)
            .is_some()
            && let Some(l) = &mut self.link
        {
            l.clear_next();
        }
        let r = &mut self.web_radio;
        // the end: the player stopped the song at its loop end since the last frame
        let key = (snap.generation, snap.loop_ends);
        let ended = r
            .ends
            .replace(key)
            .is_some_and(|p| p.0 == key.0 && p.1 != key.1);
        if ended && r.picked.is_none() {
            // a waiting song the player did not start (a restarted worklet) is not wanted now
            if r.queued.take().is_some()
                && let Some(l) = &mut self.link
            {
                l.clear_next();
            }
            if self.asks_to_save() {
                self.status = Some(
                    "Radio Mode keeps this song: it is modified. Save it, or turn Radio Mode \
                     off and on, for the next one"
                        .into(),
                );
            } else if let Some(p) = self.web_radio_pick() {
                let r = &mut self.web_radio;
                r.picked = Some((serial, now));
                r.play_due = true;
                self.web_open_song(&p);
            }
            return;
        }
        let r = &self.web_radio;
        if r.next.is_none()
            && r.prefetch_for != serial
            && r.picked.is_none()
            && !r.play_due
            && snap.playing
            && !download_shown()
            && !self.asking()
        {
            self.web_radio_prefetch();
        }
        // the song picked ahead is downloaded: the player gets it as its waiting song
        let r = &self.web_radio;
        let done = r.next.as_ref().is_some_and(|p| {
            PREFETCH.with_borrow(|a| a.as_ref() == Some(&(p.clone(), Ahead::Done)))
        });
        if done
            && r.queued.is_none()
            && r.queue_for != serial
            && r.picked.is_none()
            && !r.play_due
            && snap.playing
            && !modified
            && !self.asking()
        {
            self.web_radio_queue();
        }
    }

    /// Sends the song picked ahead, downloaded with its mod, to the player as its waiting
    /// song (task-354, `Link::queue_next`): read and built as an open would, with the mod the
    /// open would use. A song that does not read, whose mod is not at hand, or that the node
    /// pool refuses is not sent; the loop end then opens it as before (and shows why).
    fn web_radio_queue(&mut self) {
        use orb_cli::mods::Kit;
        self.web_radio.queue_for = self.doc_serial;
        let Some(path) = self.web_radio.next.clone() else {
            return;
        };
        let Ok(opened) = crate::session::open_song(&path) else {
            return;
        };
        let mod_name = opened.engine.mod_name.clone();
        let kit = if mod_name == orb_cli::mods::STANDARD {
            Kit::Standard
        } else {
            match self.resolve_mod_file(&mod_name) {
                Ok(Some(m)) if !orb_cli::fs::is_lazy(&m) => Kit::Mod(m),
                _ => return,
            }
        };
        let Ok(samples) = self.kit_samples(&kit) else {
            return;
        };
        let id = self.web_radio.queued_id.wrapping_add(1).max(1);
        let Some(link) = &mut self.link else { return };
        if link.queue_next(id, &opened.engine, samples).is_err() {
            return;
        }
        let r = &mut self.web_radio;
        r.queued_id = id;
        r.queued = Some(Queued {
            id,
            behind: self.doc_serial,
            path,
            opened,
            mod_name,
            kit,
        });
    }

    /// The player started the waiting song `q` at the loop end (task-354): it becomes the open
    /// document as an open makes it (the panel, the title, the address, the next pick ahead),
    /// with nothing sent to the player, which plays it already.
    ///
    /// Only while it is still wanted (the review of task-354): the player may have started it
    /// in the same frame that the page did what drops it.
    /// - Another document opened since it was queued: that open sent its Stop and Load, which the
    ///   player applies after this switch (a switch seen in a snapshot ran before them), so the
    ///   opened song replaces the started one there; the page keeps its document.
    /// - The open song was edited: radio mode keeps an edited song (section 9.5), so the document,
    ///   edits included, goes back into the player as a restarted worklet gets it
    ///   (`Link::rebuild_song`, `Link::reload`: stopped at its start), and the status line says
    ///   why, as at a loop end.
    fn web_radio_started(&mut self, q: Queued) {
        if q.behind != self.doc_serial || self.asks_to_save() {
            if let Some(link) = &mut self.link {
                link.refuse_next();
            }
            if q.behind == self.doc_serial {
                self.web_radio_keep_edited();
            }
            return;
        }
        let Some(link) = &mut self.link else { return };
        if !link.next_started(&q.opened.engine, &mut self.panel) {
            return;
        }
        web_sys::console::log_1(
            &format!(
                "OpenRB-338: Radio Mode: {} started at the loop end",
                file_name(&q.path)
            )
            .into(),
        );
        self.settle(
            Some(q.path),
            q.opened.source,
            q.opened.facts_1x,
            q.mod_name,
            q.kit,
        );
        let r = &mut self.web_radio;
        r.seen = self.doc_serial;
        r.picked = None;
        r.play_due = false;
        r.next = None;
        r.ends = None;
    }

    /// The player started the waiting song although the open song was edited meanwhile
    /// ([`App::web_radio_started`]): the open song, as Save writes it, is loaded into the player
    /// again, stopped, and the panel stays.
    fn web_radio_keep_edited(&mut self) {
        let song = self.song_for_save().and_then(|s| {
            orb_engine::load::convert(&s).map_err(|e| format!("cannot load the song: {e:?}"))
        });
        let Some(link) = &mut self.link else { return };
        match song.map(|s| link.rebuild_song(&s)) {
            Ok(Ok(e)) => link.reload(e, &mut self.panel),
            Ok(Err(_)) => return self.fail(orb_engine::frame::LoadRefused::ALERT),
            Err(e) => return self.fail(e),
        }
        self.status = Some(
            "Radio Mode keeps this song: it is modified. Save it, or turn Radio Mode off and on, \
             for the next one"
                .into(),
        );
    }

    /// While the page is hidden (task-354): eframe runs no frame there, only `App::logic` at
    /// the pace of the browser's timers, so radio mode does here what its frame does (the
    /// player's snapshots, the switch and the next pick ahead, the title and the address).
    pub fn web_hidden_logic(&mut self, ctx: &egui::Context) {
        if !window()
            .and_then(|w| w.document())
            .is_some_and(|d| d.hidden())
        {
            return;
        }
        for p in take_picked() {
            self.web_picked(p);
        }
        self.web_radio_frame();
        if let Some(link) = &mut self.link {
            link.sync(&mut self.panel);
        }
        set_title(&self.page_title_text());
        self.web_nav_frame();
        if self.web_radio.on {
            // the next call, at the browser's next timer
            ctx.request_repaint();
        }
    }

    /// The browser went Back or Forward to the history entry `n` (task-326): the song its link
    /// names opens through the normal path (an entry with no link is File > New), unless that
    /// song is open already. A song that does not open (the prompt cancelled, a failed
    /// download) sends the browser back to the entry it left ([`App::web_nav_frame`]).
    fn web_popstate(&mut self, link: Option<crate::collection::Link>, n: i64) {
        let from = HIST_N.replace(n);
        if link == self.web_nav.doc_link {
            return;
        }
        self.web_nav.from = Some(from);
        match link {
            Some(l) => self.web_open_link(l),
            None => self.command(crate::menu::Cmd::New),
        }
    }

    /// The address bar follows the page (task-326, `docs/web.md` section 9.4), each frame:
    /// - a new document: a collection song or mod demo is pushed as a history entry (Back and
    ///   Forward go between them); a local file or New removes the link (replaced, no entry); a
    ///   link's `mod` is applied once its song is open;
    /// - a change of the song's mod (Mods menu, a collection mod chosen, a variant): `mod` is set,
    ///   or removed when it is the mod the song resolves to by itself (replaced, no entry);
    /// - `?skin=` names the skin shown, replaced (no entry) when View switches it;
    /// - a Back or Forward whose song did not open (settled: no prompt, download or read left) goes
    ///   back to the entry it left.
    fn web_nav_frame(&mut self) {
        use crate::collection::{Link, with_skin};
        let q = location_search();
        let cur = Link::parse(&q);
        let mut want = cur.clone();
        let mut push = false;
        let mut new_doc = false;
        if self.doc_serial != self.web_nav.seen {
            self.web_nav.seen = self.doc_serial;
            // (the first documents of a load wait for the page's own link to be opened)
            if self.web_nav.initial.is_none() {
                new_doc = true;
                self.web_nav.demo = self.web_nav.demo_of.take();
                let pending = self
                    .web_nav
                    .pending_mod
                    .take()
                    .filter(|(s, _)| self.doc.path.as_deref() == Some(s.as_path()));
                if let Some((_, m)) = pending {
                    // the address keeps the link's mod while it is applied
                    if orb_cli::fs::is_lazy(&m) {
                        self.web_load_then(m.clone(), Picked::LinkMod(m));
                    } else {
                        self.web_link_mod(&m);
                    }
                } else {
                    let link = self.web_doc_link();
                    push = link.is_some() && link != cur;
                    want = link;
                }
            }
        }
        let doc_link = self.web_doc_link();
        let reading = self
            .status
            .as_deref()
            .is_some_and(|s| s.starts_with("Reading "));
        if !new_doc
            && doc_link != cur
            && !self.asking()
            && !reading
            && self.web_nav.pending_mod.is_none()
            && self.web_nav.from.is_none()
            && self.web_nav.initial.is_none()
        {
            // the song's mod changed, or the document is not what the address names
            want = doc_link.clone();
        }
        self.web_nav.doc_link = doc_link;
        // radio mode is in the address (task-338), also while a link's is yet to be turned on
        let radio = self.web_radio.on || self.web_nav.initial_radio;
        let target = crate::collection::with_radio(
            &with_skin(&Link::with_link(&q, want.as_ref()), self.theme().name()),
            radio,
        );
        if target != q {
            set_url(&target, push);
        }
        if let Some(from) = self.web_nav.from
            && !self.asking()
            && !reading
            && self.web_nav.initial.is_none()
        {
            self.web_nav.from = None;
            self.web_nav.pending_mod = None;
            if Link::parse(&location_search()) != self.web_nav.doc_link {
                let at = HIST_N.get();
                if from != at {
                    if let Some(h) = history() {
                        let _ = h.go_with_delta((from - at) as i32);
                    }
                } else {
                    let q = location_search();
                    let t = Link::with_link(&q, self.web_nav.doc_link.as_ref());
                    set_url(&with_skin(&t, self.theme().name()), false);
                }
            }
        }
    }

    /// File > Open from Collection...: the in-app browser on the song collection, in the folder of
    /// the last song chosen there. While the index loads, or when it could not be read, a
    /// message says so (and a failed index is asked for again).
    pub fn web_open_collection(&mut self) {
        match COLLECTION.with_borrow(|c| c.clone()) {
            CollectionState::Ready(..) => {
                let dir = self
                    .settings
                    .last_song_dir
                    .clone()
                    .filter(|d| d.starts_with(COLLECTION_SONGS) && orb_cli::fs::is_dir(d))
                    .unwrap_or_else(|| PathBuf::from(COLLECTION_SONGS));
                self.open_browser_in(crate::browser::Mode::OpenSong, &dir);
            }
            CollectionState::Loading => {
                self.status =
                    Some("The collection index is still loading; try again in a moment".into())
            }
            CollectionState::Failed(e) => {
                self.fail(format!("The collection is not available: {e}"));
                load_index();
            }
        }
    }

    /// Mods > Use Collection checked again (task-174, the user's review of 2026-11-27): the Mods
    /// folder is the mod collection again; the picked folder is no longer used (its files stay
    /// in memory: the song may play one of its mods). The Mods menu is read again.
    pub fn web_use_collection(&mut self) {
        let _ = orb_cli::fs::create_dir_all(Path::new(COLLECTION_MODS));
        self.settings
            .set_mods_dir(Some(PathBuf::from(COLLECTION_MODS)));
        if let Err(e) = self.settings.save() {
            self.fail(e);
        }
        self.refresh_mods();
        let n = self
            .mods()
            .and_then(|m| m.as_ref().ok())
            .map_or(0, |m| m.len());
        self.status = Some(format!(
            "Mods from the collection: {n} mod{}",
            if n == 1 { "" } else { "s" }
        ));
    }

    /// Draws the download dialog while a collection file downloads (the name, a bar, Cancel)
    /// or after it failed (the error, Close). Esc cancels or closes.
    pub fn web_download_ui(&mut self, ctx: &egui::Context) {
        use crate::palette::{INK, INK_DIM, SLATE_DARK, SLATE_LINE};
        let Some(d) = DOWNLOAD.with_borrow(|d| d.clone()) else {
            return;
        };
        let esc = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                || (d.error.is_some() && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        });
        let frame = egui::Frame::new()
            .fill(SLATE_DARK)
            .stroke(egui::Stroke::new(1.0, SLATE_LINE))
            .inner_margin(egui::Margin::same(12))
            .corner_radius(3.0);
        let mut close = esc;
        egui::Modal::new(egui::Id::unique("orb_download"))
            .frame(frame)
            .backdrop_color(egui::Color32::from_black_alpha(120))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.visuals_mut().override_text_color = Some(INK);
                let title = if d.error.is_some() {
                    "Download failed"
                } else {
                    "Downloading"
                };
                ui.label(egui::RichText::new(title).strong().size(15.0));
                ui.add_space(4.0);
                ui.label(&d.name);
                ui.add_space(4.0);
                match &d.error {
                    Some(e) => {
                        ui.colored_label(egui::Color32::from_rgb(0xe2, 0x41, 0x3b), e);
                    }
                    None => {
                        let f = if d.total > 0 {
                            (d.done as f32 / d.total as f32).min(1.0)
                        } else {
                            0.0
                        };
                        ui.add(egui::ProgressBar::new(f).desired_width(360.0));
                        ui.label(
                            egui::RichText::new(format!(
                                "{} of {}",
                                crate::browser::human_size(d.done),
                                crate::browser::human_size(d.total)
                            ))
                            .color(INK_DIM),
                        );
                    }
                }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = if d.error.is_some() { "Close" } else { "Cancel" };
                    if ui.button(text).clicked() {
                        close = true;
                    }
                });
            });
        if close {
            cancel_download(true);
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}
