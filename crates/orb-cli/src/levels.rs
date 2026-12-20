//! `orb levels`: measures a song (rendered as `orb render` does) or a WAV/FLAC render per bar:
//! the peak and the RMS in dBFS, the brightness, the "silent" and "CLIPS" marks, optionally the
//! RMS of each 16th, a summary per range of bars, and one machine alone. The numbers are those
//! of the script levels.py that `orb help composing` (section 10) used to give, computed the
//! same way.

use std::path::{Path, PathBuf};

use orb_cli::mods::ModOpts;
use orb_cli::render::{Renderer, load_song, warn_unsupported};
use orb_cli::{Fail, fail};
use orb_engine::song::{Song, TICKS_PER_BAR};
use serde_json::{Value, json};

const RATE: f64 = 44100.0;

/// A bar's window starts this many frames early: a hit starts up to 63 frames before its time.
const EARLY: usize = 64;

/// A bar whose peak stays below this (dBFS) is "silent".
const SILENT_DB: f64 = -60.0;

pub struct Args {
    pub input: PathBuf,
    pub range: Option<(u32, u32)>,
    pub steps: bool,
    pub solo: Option<String>,
    pub sections: Option<String>,
    pub tempo: Option<f64>,
    pub idle_blocks: u32,
    pub mods: ModOpts,
    pub json: bool,
}

/// What of a stretch of samples `orb levels` reports.
struct Stat {
    peak: u32,
    peak_db: f64,
    rms_db: f64,
    hz: f64,
}

impl Stat {
    /// The mark: "silent" below -60 dBFS, "CLIPS" at full scale, else none.
    fn mark(&self) -> Option<&'static str> {
        if self.peak_db < SILENT_DB {
            Some("silent")
        } else if self.peak >= 32767 {
            Some("CLIPS")
        } else {
            None
        }
    }
}

fn db(x: f64) -> f64 {
    if x != 0.0 {
        20.0 * (x / 32768.0).log10()
    } else {
        f64::NEG_INFINITY
    }
}

fn rms(s: &[i16]) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let sum: i64 = s.iter().map(|&x| x as i64 * x as i64).sum();
    (sum as f64 / s.len() as f64).sqrt()
}

/// The measurements of interleaved stereo samples `s`: the peak and the RMS over both channels,
/// the brightness of the left channel: the frequency of a sine wave whose slope is as steep as
/// the sound's.
fn stat(s: &[i16]) -> Stat {
    let peak = s
        .iter()
        .map(|&x| (x as i32).unsigned_abs())
        .max()
        .unwrap_or(0);
    let m: Vec<i16> = s.iter().step_by(2).copied().collect();
    let r = rms(&m);
    let slope = if m.is_empty() {
        0.0
    } else {
        let sum: i64 = m
            .windows(2)
            .map(|w| {
                let d = w[1] as i64 - w[0] as i64;
                d * d
            })
            .sum();
        (sum as f64 / m.len() as f64).sqrt()
    };
    let hz = if r != 0.0 {
        RATE / std::f64::consts::PI * (slope / 2.0 / r).min(1.0).asin()
    } else {
        0.0
    };
    Stat {
        peak,
        peak_db: db(peak as f64),
        rms_db: db(rms(s)),
        hz,
    }
}

/// Python's `round`: halves to even.
fn round(x: f64) -> usize {
    x.round_ties_even() as usize
}

/// The frame where bar index `n`'s window starts: 64 frames before the bar.
fn edge(n: usize, fpb: f64) -> usize {
    round(n as f64 * fpb).saturating_sub(EARLY)
}

/// "1:8,9:24" as inclusive ranges of bar numbers.
fn parse_sections(s: &str) -> Result<Vec<(u32, u32)>, Fail> {
    let bad = || {
        fail(
            2,
            format!("--sections {s:?}: expected FIRST:LAST,... in bars, e.g. 1:8,9:24"),
        )
    };
    s.split(',')
        .map(|part| {
            let (a, b) = part.split_once(':').ok_or_else(bad)?;
            let a: u32 = a.trim().parse().map_err(|_| bad())?;
            let b: u32 = b.trim().parse().map_err(|_| bad())?;
            if a < 1 || a > b {
                return Err(fail(
                    2,
                    format!("--sections {part:?}: bars count from 1, FIRST must not pass LAST"),
                ));
            }
            Ok((a, b))
        })
        .collect()
}

/// The channel of `--solo`: 0 303-1, 1 303-2, 2 808, 3 909.
fn solo_channel(s: &str) -> Result<usize, Fail> {
    ["303-1", "303-2", "808", "909"]
        .iter()
        .position(|n| *n == s)
        .ok_or_else(|| {
            fail(
                2,
                format!("--solo {s:?}: expected 303-1, 303-2, 808 or 909"),
            )
        })
}

/// A file's audio: `Some` samples when it is a WAV or a FLAC (by its first bytes).
fn read_audio(p: &Path) -> Result<Option<Vec<i16>>, Fail> {
    use std::io::Read;
    let mut head = [0u8; 4];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| fail(1, format!("{}: cannot read: {e}", p.display())))?;
    match &head[..n] {
        b"RIFF" => {
            let b = std::fs::read(p)
                .map_err(|e| fail(1, format!("{}: cannot read: {e}", p.display())))?;
            crate::compare::wav_samples(p, &b).map(Some)
        }
        b"fLaC" => crate::compare::flac_samples(p).map(Some),
        _ => Ok(None),
    }
}

pub fn run(a: &Args) -> Result<String, Fail> {
    let sections = a.sections.as_deref().map(parse_sections).transpose()?;
    let solo = a.solo.as_deref().map(solo_channel).transpose()?;
    if a.steps && sections.is_some() {
        return Err(fail(
            2,
            "--steps and --sections cannot be combined: sections print one line per range",
        ));
    }
    // the samples, the tempo and the song position of the first bar (0 for a file)
    let (pcm, bpm, first) = match read_audio(&a.input)? {
        Some(pcm) => {
            if a.range.is_some() || a.solo.is_some() {
                return Err(fail(
                    2,
                    "--range and --solo render a song: give an .rbs, not a WAV or FLAC",
                ));
            }
            let bpm = a
                .tempo
                .ok_or_else(|| fail(2, "a WAV or FLAC needs --tempo BPM (a song has its own)"))?;
            (pcm, bpm, 0)
        }
        None => {
            if a.tempo.is_some() {
                return Err(fail(
                    2,
                    "--tempo is for a WAV or FLAC: a song has its own tempo, which it renders at",
                ));
            }
            let mut song: Song = load_song(&a.input)?;
            if let Some((start, end)) = a.range {
                song.globals.loop_start = start;
                song.globals.loop_end = end;
            }
            if let Some(c) = solo {
                for (i, ch) in song.mixer.channels.iter_mut().enumerate() {
                    if i != c {
                        ch.enabled = 0;
                    }
                }
            }
            warn_unsupported(&song);
            let bpm = song.globals.tempo as f64 / 1000.0;
            let first = song.globals.loop_start / TICKS_PER_BAR;
            let label = a.input.display().to_string();
            let pcm = Renderer::new(a.mods.clone()).render(&label, &song, a.idle_blocks)?;
            (pcm, bpm, first)
        }
    };
    if !(1.0..=1000.0).contains(&bpm) {
        return Err(fail(2, format!("--tempo {bpm}: expected 1 to 1000 BPM")));
    }
    let fpb = RATE * 240.0 / bpm;
    // the bars: one for each whose start is inside the samples; a window is [x, y) in samples
    let mut windows = Vec::new();
    while pcm.len() > 2 * round(windows.len() as f64 * fpb) {
        let n = windows.len();
        windows.push((
            (2 * edge(n, fpb)).min(pcm.len()),
            (2 * edge(n + 1, fpb)).min(pcm.len()),
        ));
    }
    let number = |i: usize| first + 1 + i as u32;
    let mut text = String::new();
    let mut doc = json!({"input": a.input.display().to_string(), "tempo_bpm": bpm});
    let mut rows = Vec::new();
    if let Some(sections) = sections {
        for (lo, hi) in sections {
            let idx: Vec<usize> = (0..windows.len())
                .filter(|&i| (lo..=hi).contains(&number(i)))
                .collect();
            let (Some(&i), Some(&j)) = (idx.first(), idx.last()) else {
                return Err(fail(
                    1,
                    format!(
                        "--sections {lo}:{hi}: no such bars (the render has bars {} to {})",
                        number(0),
                        number(windows.len().saturating_sub(1))
                    ),
                ));
            };
            let st = stat(&pcm[windows[i].0..windows[j].1]);
            text += &line(&format!("bars {}-{}", number(i), number(j)), &st, None);
            rows.push(entry(
                json!({"first": number(i), "last": number(j)}),
                &st,
                None,
            ));
        }
        doc["sections"] = Value::Array(rows);
    } else {
        for (i, &(x, y)) in windows.iter().enumerate() {
            let s = &pcm[x..y];
            let st = stat(s);
            let steps = a.steps.then(|| step_rms(s, i, fpb));
            text += &line(&format!("bar {:4}", number(i)), &st, steps.as_deref());
            rows.push(entry(json!({"bar": number(i)}), &st, steps.as_deref()));
        }
        doc["bars"] = Value::Array(rows);
    }
    if a.json {
        Ok(serde_json::to_string_pretty(&doc).unwrap() + "\n")
    } else {
        Ok(text)
    }
}

/// The RMS in dBFS of each 16th of bar `n`'s window `s`: the window's nominal length cut in 16
/// (the last bar's samples may fall short of it).
fn step_rms(s: &[i16], n: usize, fpb: f64) -> Vec<f64> {
    let len = (edge(n + 1, fpb) - edge(n, fpb)) as f64;
    let cut: Vec<usize> = (0..=16)
        .map(|k| (2 * round(k as f64 * len / 16.0)).min(s.len()))
        .collect();
    (0..16).map(|k| db(rms(&s[cut[k]..cut[k + 1]]))).collect()
}

fn line(label: &str, st: &Stat, steps: Option<&[f64]>) -> String {
    let mut l = format!(
        "{label}  peak {:6.1}  rms {:6.1}  bright {:5.0} Hz",
        st.peak_db, st.rms_db, st.hz
    );
    if let Some(v) = steps {
        l += "  steps";
        for x in v {
            l += &format!(" {x:4.0}");
        }
    }
    if let Some(m) = st.mark() {
        l += "  ";
        l += m;
    }
    l + "\n"
}

/// A level for JSON: null for silence (minus infinity has no JSON form).
fn level(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

fn entry(mut head: Value, st: &Stat, steps: Option<&[f64]>) -> Value {
    head["peak_db"] = level(st.peak_db);
    head["rms_db"] = level(st.rms_db);
    head["bright_hz"] = json!(st.hz);
    head["mark"] = json!(st.mark());
    if let Some(v) = steps {
        head["steps_db"] = Value::Array(v.iter().map(|&x| level(x)).collect());
    }
    head
}
