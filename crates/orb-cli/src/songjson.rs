//! `orb to-json` and `orb from-json` (task-319, `docs/song_json.md`): a song as the readable
//! JSON of [`rbs::json`].
//!
//! The document keeps what the song sounds like and what `orb info` shows, not the file's bytes:
//! [`engine_view`] takes the song as the engine holds it after the original's load (the 4.0 and
//! 4.1 conversions, the events the load accepts at the positions it gives them, a 1.x song's
//! import; `orb_engine::load`) and writes it as an RBS 4.2 song, which the document then holds.
//! So `from-json` of a `to-json` document gives an RBS 4.2 song that renders as the original.

use std::collections::BTreeMap;
use std::path::Path;

use orb_engine::song::{Song as EngineSong, TICKS_PER_POS};
use rbs::json::{self, JsonError};

use crate::info::Usri1x;
use crate::render::{Loaded, Parsed, read_song};
use crate::{Fail, fail};

/// The song `loaded` as an RBS 4.2 song that the engine loads into the same state: every
/// device block and pattern as the load made it, each track as the DLL's list after the
/// inserts (one value per tick and controller, the last inserted; `sub_10014750`,
/// `docs/song_load.md` 12.6), sorted by position and controller, and the song information.
pub fn engine_view(loaded: &Loaded) -> rbs::Song {
    let e = &loaded.song;
    let mut s = rbs::Song::empty();
    match &loaded.parsed {
        Parsed::Rbs(src) => {
            s.usri.window_title = src.usri.window_title.clone();
            s.usri.text = src.usri.text.clone();
            s.usri.web_page = src.usri.web_page.clone();
            s.usri.show_on_open = src.usri.show_on_open;
            s.head.copyright = src.head.copyright.clone();
            s.glob.mod_ftp = src.glob.mod_ftp.clone();
            s.glob.mod_www = src.glob.mod_www.clone();
        }
        Parsed::Rb1x(src) => {
            // the import copies these into the document's USRI fields (docs/song_load.md 12.6)
            let u = Usri1x::of(src);
            s.usri.window_title = u.title;
            s.usri.text = u.text;
            s.usri.web_page = u.web_page;
            s.usri.show_on_open = u.show_on_open;
        }
    }
    fill(&mut s, e);
    if matches!(loaded.parsed, Parsed::Rb1x(_)) {
        // the import sends no 909 block but `4/74 {0, 0}`, the live enabled byte 0
        // (0x431747, orb_engine::load::rb1x::TR909_OFF): the 909 is off
        s.tr909.params[0] = 0;
    }
    s
}

/// Copies the engine song's globals, blocks, patterns and tracks into `s`.
fn fill(s: &mut rbs::Song, e: &EngineSong) {
    let g = &e.globals;
    s.glob.mod_name = e.mod_name.clone();
    s.glob.song_mode = g.song_mode;
    s.glob.loop_on = g.loop_on;
    s.glob.tempo = g.tempo;
    s.glob.loop_start = g.loop_start;
    s.glob.loop_end = g.loop_end;
    s.glob.shuffle = g.shuffle;
    s.glob.vintage = g.vintage;
    s.mixer.master = e.mixer.master;
    s.mixer.comp_id = e.mixer.comp_id;
    s.mixer.pcf_id = e.mixer.pcf_id;
    for (d, c) in s.mixer.channels.iter_mut().zip(&e.mixer.channels) {
        *d = rbs::MixChannel {
            enabled: c.enabled,
            level: c.level,
            pan: c.pan,
            delay_send: c.delay_send,
            dist: c.dist,
        };
    }
    s.delay.values = e.delay.params[..5].to_vec();
    s.pcf.values = e.pcf.params[..7].to_vec();
    s.dist.values = e.dist.params[..3].to_vec();
    s.comp.values = e.comp.params[..3].to_vec();
    for (d, t) in s.tb303.iter_mut().zip(&e.tb303) {
        d.params.copy_from_slice(&t.params[..9]);
        for (dp, p) in d.patterns.iter_mut().zip(&t.patterns) {
            dp.shuffle = p.shuffle;
            dp.length = p.length;
            for (ds, st) in dp.steps.iter_mut().zip(&p.steps) {
                *ds = rbs::Step303 {
                    note: st.note,
                    slide: st.slide,
                    accent: st.accent,
                    up: st.up,
                    down: st.down,
                    rest: st.rest,
                    flags_hi: 0,
                };
            }
        }
    }
    s.tr808.params = e.tr808.params[..29].to_vec();
    s.tr909.params = e.tr909.params[..30].to_vec();
    for (dst, src) in [
        (&mut s.tr808.patterns, &e.tr808.patterns),
        (&mut s.tr909.patterns, &e.tr909.patterns),
    ] {
        for (d, p) in dst.iter_mut().zip(src) {
            d.shuffle = p.shuffle;
            d.length = p.length;
            d.steps = p.steps;
        }
    }
    for (t, events) in e.tracks.iter().enumerate() {
        let mut list = BTreeMap::new();
        for ev in events {
            list.insert((ev.tick / TICKS_PER_POS, ev.ctrl), ev.value);
        }
        s.tracks[t].events = list
            .into_iter()
            .map(|((pos, ctrl), value)| rbs::Event { pos, ctrl, value })
            .collect();
    }
}

/// The JSON document of the song file `input`.
pub fn to_json(input: &Path) -> Result<String, Fail> {
    let loaded = read_song(input)?;
    let song = engine_view(&loaded);
    json::song_to_json(&song).map_err(|e| fail(1, format!("{}: {e}", input.display())))
}

/// The song of the document `text` (named `label` in errors), on top of the song file `base`
/// (`--merge-onto`) or of the default new song.
pub fn from_json(text: &str, label: &str, base: Option<&Path>) -> Result<rbs::Song, Fail> {
    let base = match base {
        Some(p) => engine_view(&read_song(p)?),
        None => json::default_song(),
    };
    json::song_from_json(text, &base).map_err(|e: JsonError| fail(1, format!("{label}: {e}")))
}

/// `orb from-json`: the song file bytes of the document `input`.
pub fn convert(input: &Path, base: Option<&Path>) -> Result<Vec<u8>, Fail> {
    let data = crate::fs::read(input)
        .map_err(|e| fail(1, format!("{}: cannot read: {e}", input.display())))?;
    let text = String::from_utf8(data)
        .map_err(|_| fail(1, format!("{}: not UTF-8 text", input.display())))?;
    let song = from_json(&text, &input.display().to_string(), base)?;
    song.write().map_err(|e| {
        fail(
            1,
            format!("{}: cannot write the song: {e}", input.display()),
        )
    })
}
