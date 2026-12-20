//! task-244: the plugin in REAPER. The committed projects of `tests/reaper/` (made by
//! `examples/reaper_fixtures.rs` from `tests/reaper/template.RPP`) are rendered through
//! REAPER's command line and compared with the plugin's process side driven in-process the way
//! REAPER drives it, and, for the note-mode drag-outs, with orb-player's pattern-mode render of
//! the same song through the same process side (`docs/plugin.md` section 7.1).
//!
//! Opt-in: the render test runs only when `ORB_REAPER` names the REAPER executable (on macOS
//! `/Applications/REAPER.app/Contents/MacOS/REAPER`) and skips with a message otherwise. CI does
//! not run it (REAPER is licensed software). The fixtures' freshness test always runs.
//!
//! REAPER runs as a new instance (`-newinst`, so a REAPER the user has open is neither used nor
//! disturbed) on a scratch resource folder of its own under `target/reaper/` (`-cfgfile
//! <scratch>/reaper.ini` moves the whole resource folder, the plugin caches included). Its
//! plugin paths list only `target/bundled`, where `cargo xtask bundle orb-plugin --release` has
//! just put the bundles; nothing is installed, and the user's REAPER configuration and caches
//! are never read or written. The plugin log (`ORB_PLUGIN_LOG`, set to a scratch file) has a
//! line per activation naming the library that runs; they must name only the fresh bundle's
//! library, so a test that ran some other copy fails.
//!
//! REAPER has no headless mode; the test keeps it out of the user's sight (task-277, macOS):
//! it starts it through `open -n -g -j -W` (a new instance, not activated, hidden, waited for;
//! `--env` passes `ORB_PLUGIN_LOG`), and a hider (`osascript` running a JXA loop, [`HIDER`])
//! hides the app again whenever REAPER unhides itself to open its windows, which `-j` alone
//! does not prevent. `open` exits 0 whatever REAPER's status, so a render counts when it wrote
//! its files. A REAPER that hangs is found by its scratch `-cfgfile` path in `ps` and killed,
//! and only that one ([`reapers_of`]). The measurements are in `docs/plugin.md` section 7.1.
//!
//! task-351: [`reaper_rebuilds_the_mixer_and_effects`] renders the test songs of
//! `tests/songs/fx_chain` as projects that rebuild ReBirth's mixer and effects with the effect
//! plugins (`reaper/chain.rs`) and compares them with `orb render` per bar (section 14.3).

#[path = "reaper/cases.rs"]
mod cases;
#[path = "reaper/chain.rs"]
mod chain;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cases::{CASES, Case, Format, Timing};
use orb_player::midi::Message;
use orb_plugin::core::{AUX_OUTPUTS, AuxOut, HostEvent, HostTransport};
use orb_plugin::instance::{self, Mode, OrbParams};
use orb_plugin::plugin_log::{LEVEL_VAR, LOG_VAR, parse_loaded_from};

/// One LSB of the int16 output.
const LSB: f32 = 1.0 / 32768.0;

/// How long one render may take before the test gives up and stops the REAPER it started.
const RENDER_TIMEOUT: Duration = Duration::from_secs(120);

/// REAPER 7.86's VST3 host writes 0 for an output sample below about 1e-16 in magnitude
/// (-320 dB; seen on the 909's device output, whose decays reach 3e-17): a device output's sample
/// counts as equal when REAPER's is 0 and the plugin's is below this.
const FLUSHED: f32 = 1e-16;

/// Ceilings, not a model: the largest differences measured (REAPER 7.86 and in-process alike;
/// the drums' equal `tests/note_clock.rs`'s at the same tempo) of a note-mode render at the
/// clip's times from the pattern's render. task-227's timing rule (a note sounds in the first
/// block at or after its frame, a step in the block whose position after its advance reaches
/// it) puts most hits one block, 64 frames, later, so the same loud hits a block apart differ
/// by about their peak, and the 303's waveform depends on when a note starts. These bounds
/// catch only gross changes; the real check against the pattern is the aligned variant
/// ([`Timing::Aligned`]: within one LSB), the clip's times are checked exactly against the
/// in-process host.
const CLIP_CEILING: [(&str, f32); 3] = [
    ("tb303_slide_clip", 0.14968872),
    ("tr808_pcf_clip", 1.5874329),
    ("tr909_pcf_clip", 1.7430725),
];

/// The drum outputs that sound in `full_mix` (the in-process host's peak over 0.01), which the
/// drum cases need to be heard on their tracks (task-305).
const DRUMS_PLAY: [&str; 5] = ["808 BD", "808 CH", "909 SD", "909 CP", "909 OH"];

/// The aux bus of a routing key.
fn routing_bus(id: &str) -> usize {
    cases::routing::ROUTING_IDS
        .iter()
        .position(|i| *i == id)
        .unwrap()
}

#[test]
fn the_fixtures_are_current() {
    let template = cases::template();
    for c in &CASES {
        for f in Format::ALL {
            let path = cases::fixture_path(c, f);
            let have = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                have == cases::project(c, f, &template),
                "{} is stale: regenerate the fixtures with `cargo run -p orb-plugin --example \
                 reaper_fixtures`",
                path.display()
            );
        }
    }
}

/// The workspace's target folder.
fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| cases::crate_dir().join("../../target"))
}

/// Builds the bundles (`cargo xtask bundle orb-plugin --release`) once per test process (the
/// render tests run in parallel, and two bundlings at once collide); their folder.
fn bundles() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(bundle).clone()
}

fn bundle() -> PathBuf {
    let root = cases::crate_dir().join("../..");
    let status = Command::new(env!("CARGO"))
        .args(["xtask", "bundle", "orb-plugin", "--release"])
        .current_dir(&root)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "cargo xtask bundle orb-plugin --release");
    let dir = target_dir().join("bundled");
    for f in Format::ALL {
        let b = dir.join(format!("OpenRB-338.{}", f.ext()));
        assert!(b.is_dir(), "no bundle {}", b.display());
    }
    dir.canonicalize().unwrap()
}

/// The `reaper.ini` key of the VST plugin path of REAPER 7.86 on macOS (a string of its
/// executable; `docs/plugin.md` section 7), and the plugin cache's file name.
struct Keys {
    vst_path: &'static str,
    vst_cache: &'static str,
}

fn keys() -> Option<Keys> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(if cfg!(target_arch = "aarch64") {
        Keys {
            vst_path: "vstpath_arm64",
            vst_cache: "reaper-vstplugins_arm64.ini",
        }
    } else {
        Keys {
            vst_path: "vstpath64",
            vst_cache: "reaper-vstplugins64.ini",
        }
    })
}

/// The scratch `reaper.ini`: the plugin path lists only `bundles`; `vstfullstate` keeps REAPER
/// from adding the default VST3 folders to them on its first start; the audio device is
/// REAPER's dummy (no CoreAudio device in or out, after `coreaudiobs` marks the audio as
/// configured), so REAPER neither asks for a device nor opens one.
fn reaper_ini(bundles: &Path, k: &Keys) -> String {
    let b = bundles.display();
    format!(
        "[REAPER]\n{}={b}\nvstfullstate=33605\ncoreaudiobs=512\n\
         coreaudioindevnew=<none>\ncoreaudiooutdevnew=<none>\n",
        k.vst_path
    )
}

/// A float WAV REAPER rendered: its rate and its frames, interleaved stereo.
fn read_wav(path: &Path) -> (u32, Vec<f32>) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&d[..4], b"RIFF");
    assert_eq!(&d[8..12], b"WAVE");
    let u16_at = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    let mut i = 12;
    let mut rate = 0;
    while i + 8 <= d.len() {
        let len = u32_at(i + 4) as usize;
        let body = i + 8;
        match &d[i..i + 4] {
            b"fmt " => {
                assert_eq!(u16_at(body), 3, "{}: IEEE float", path.display());
                assert_eq!(u16_at(body + 2), 2, "{}: stereo", path.display());
                assert_eq!(u16_at(body + 14), 32, "{}: 32 bits", path.display());
                rate = u32_at(body + 4);
            }
            b"data" => {
                let s = d[body..body + len]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&b| f32::from_le_bytes(b))
                    .collect();
                return (rate, s);
            }
            _ => {}
        }
        i = body + len + (len & 1);
    }
    panic!("{}: no data chunk", path.display())
}

/// What one REAPER render gave: the rendered files by name (without `.wav`).
struct Render {
    dir: PathBuf,
    files: BTreeMap<String, Vec<f32>>,
}

impl Render {
    fn get(&self, name: &str) -> &[f32] {
        self.files
            .get(name)
            .unwrap_or_else(|| panic!("{}: no {name}.wav", self.dir.display()))
    }
}

/// The pids of the REAPERs `ps` lists (`ps -axww -o pid=,command=`) that run with `ini` as
/// their `-cfgfile` and `-renderproject` after it. The match is the exact argument pair, and
/// the process must be an app's executable (`.../Contents/MacOS/...`), so neither `open` (whose
/// command line carries the same arguments) nor a REAPER on another configuration, the user's
/// included, can match.
fn reapers_of(ps: &str, ini: &Path) -> Vec<u32> {
    let pair = format!(" -cfgfile {} -renderproject ", ini.display());
    ps.lines()
        .filter_map(|l| {
            let (pid, cmd) = l.trim_start().split_once(' ')?;
            // what precedes the pair: the executable path (it may contain " -") and the
            // arguments before `-cfgfile`
            let before = &cmd[..cmd.find(&pair)?];
            before
                .contains(".app/Contents/MacOS/")
                .then(|| pid.parse().ok())
                .flatten()
        })
        .collect()
}

/// The pids of the REAPERs this test started on `ini` (see [`reapers_of`]); none when `ps`
/// cannot run (this is also called while unwinding, so it must not panic).
fn find_reapers(ini: &Path) -> Vec<u32> {
    Command::new("ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
        .map(|o| reapers_of(&String::from_utf8_lossy(&o.stdout), ini))
        .unwrap_or_default()
}

/// Everything one hidden run starts, stopped when it goes out of scope, on every exit path
/// including a panic: the hider, `open`, and the REAPERs found by the scratch `ini` (REAPER is
/// started by LaunchServices, not by this process, so it would outlive both). A Ctrl-C kills
/// the test process without running this; see docs/plugin.md 7.1 for the cleanup by hand.
struct Started<'a> {
    ini: &'a Path,
    hider: std::process::Child,
    open: Option<std::process::Child>,
    /// `open` was killed before REAPER may have been started: look again after a while.
    settle: bool,
}

impl Started<'_> {
    fn kill_reapers(&self) {
        for pid in find_reapers(self.ini) {
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
    }
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        if let Some(open) = &mut self.open {
            let _ = open.kill();
            let _ = open.wait();
        }
        self.kill_reapers();
        if self.settle {
            // LaunchServices may still start the REAPER `open` asked for
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(300));
                self.kill_reapers();
            }
        }
        let _ = self.hider.kill();
        let _ = self.hider.wait();
    }
}

/// The hider: a JXA script that waits for a pid on its standard input (started before REAPER,
/// so that its start-up, 0.3 s, is not spent after the first window) and then keeps that app
/// hidden until it is gone: `open -j` starts REAPER hidden, but REAPER unhides itself when it
/// opens its windows, so the loop (5 ms) hides it again whenever it is not hidden.
const HIDER: &str = "\
ObjC.import('AppKit');
const text = $.NSString.alloc.initWithDataEncoding(
  $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile, $.NSUTF8StringEncoding);
const pid = parseInt(ObjC.unwrap(text));
// The lookup is nil until the process is known to NSWorkspace: keep looping then; the end is
// isTerminated, or nil again after it was seen (a gone process), or 60 s of nil.
// (a nil lookup is an object whose properties are undefined).
let seen = false;
const t0 = Date.now();
for (;;) {
  const a = $.NSRunningApplication.runningApplicationWithProcessIdentifier(pid);
  const nil = a.isTerminated === undefined;
  if (!nil && a.isTerminated) break;
  if (nil && (seen || Date.now() - t0 > 60000)) break;
  if (!nil) {
    seen = true;
    if (!a.isHidden) a.hide;
  }
  $.NSThread.sleepForTimeInterval(0.005);
}
";

/// Starts the hider ([`HIDER`]); the pid goes to its standard input.
fn start_hider() -> std::process::Child {
    Command::new("osascript")
        .args(["-l", "JavaScript", "-e", HIDER])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("osascript runs")
}

/// Runs REAPER on macOS through `open`, so that it neither shows a window nor takes the focus:
/// `-n` a new instance, `-g` not activated, `-j` hidden, `-W` waits for it to exit; `--env`
/// because `open` does not pass this process's environment; [`HIDER`] keeps its windows
/// hidden. `open` exits 0 whatever REAPER's status, so the caller checks the render. A REAPER
/// that does not finish in `timeout` is killed, found by its scratch `ini` ([`find_reapers`]):
/// the child here is `open`, and no other REAPER is touched.
fn run_hidden(
    exe: &Path,
    ini: &Path,
    rpp: &Path,
    log: &Path,
    timeout: Duration,
) -> Result<(), String> {
    let app = exe
        .ancestors()
        .nth(3)
        .filter(|a| a.extension().is_some_and(|e| e == "app"))
        .ok_or_else(|| format!("{} is not inside a .app bundle", exe.display()))?;
    let mut st = Started {
        ini,
        hider: start_hider(),
        open: None,
        settle: false,
    };
    // let it get to its read before REAPER starts
    std::thread::sleep(Duration::from_millis(500));
    let mut cmd = Command::new("open");
    cmd.args(["-n", "-g", "-j", "-W", "-a"]).arg(app);
    // `open` does not pass this process's environment: the plugin's variables go by `--env`
    cmd.arg("--env").arg(format!("{LOG_VAR}={}", log.display()));
    for var in [LEVEL_VAR, orb_plugin::editor::SIZE_LOG_VAR] {
        if let Some(v) = std::env::var_os(var) {
            let mut kv = std::ffi::OsString::from(format!("{var}="));
            kv.push(v);
            cmd.arg("--env").arg(kv);
        }
    }
    cmd.args([
        "--args",
        "-newinst",
        "-nosplash",
        "-ignoreerrors",
        "-cfgfile",
    ])
    .arg(ini)
    .arg("-renderproject")
    .arg(rpp)
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    st.open = Some(cmd.spawn().map_err(|e| format!("open: {e}"))?);
    let t0 = Instant::now();
    let mut found = false;
    loop {
        match st.open.as_mut().unwrap().try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("open {s}")),
            Ok(None) => {}
            Err(e) => return Err(format!("waiting for open: {e}")),
        }
        if !found && let Some(&pid) = find_reapers(ini).first() {
            // closing the pipe ends the pid for the hider
            let mut stdin = st.hider.stdin.take().unwrap();
            let _ = write!(stdin, "{pid}");
            found = true;
        }
        if t0.elapsed() > timeout {
            // `Started` kills `open` and the REAPER, looking again for a late one
            st.settle = true;
            return Err(format!("REAPER did not finish in {timeout:?} (a dialog?)"));
        }
        // fast until REAPER is found, so that the hider has it before its first window
        std::thread::sleep(Duration::from_millis(if found { 100 } else { 10 }));
    }
}

/// [`reapers_of`] matches only the REAPER on the given scratch configuration.
#[test]
fn only_the_reaper_of_the_scratch_configuration_matches() {
    let ini = Path::new("/w/target/reaper/a.vst3/resources/reaper.ini");
    let ps = "\
  101 /Applications/REAPER.app/Contents/MacOS/REAPER
  102 /Applications/REAPER.app/Contents/MacOS/REAPER -newinst -nosplash -ignoreerrors \\
 -cfgfile /w/target/reaper/b.vst3/resources/reaper.ini -renderproject /w/b.RPP
  103 open -n -g -j -W -a /Applications/REAPER.app --args -newinst -nosplash -ignoreerrors \\
 -cfgfile /w/target/reaper/a.vst3/resources/reaper.ini -renderproject /w/a.RPP
  104 /Applications/REAPER.app/Contents/MacOS/REAPER -newinst -nosplash -ignoreerrors \\
 -cfgfile /x/w/target/reaper/a.vst3/resources/reaper.ini -renderproject /w/a.RPP
  105 /Applications/REAPER.app/Contents/MacOS/REAPER -newinst -nosplash -ignoreerrors \\
 -cfgfile /w/target/reaper/a.vst3/resources/reaper.ini -renderproject /w/a.RPP
  106 /Apps/My -x/REAPER.app/Contents/MacOS/REAPER -newinst -nosplash -ignoreerrors \\
 -cfgfile /w/target/reaper/a.vst3/resources/reaper.ini -renderproject /w/a.RPP
";
    // the two-line entries above are one line each in the real `ps` output
    let ps = ps.replace("\\\n", "");
    assert_eq!(reapers_of(&ps, ini), [105, 106]);
}

/// Renders the fixture of `c` for `f` with REAPER (`exe`) on a scratch resource folder,
/// `target/reaper/<case>.<format>/`, and checks that it ran the fresh bundle.
fn render(exe: &Path, bundles: &Path, k: &Keys, c: &Case, f: Format) -> Render {
    let text = std::fs::read_to_string(cases::fixture_path(c, f)).unwrap();
    let id = format!("{}.{}", c.name, f.ext());
    let frames = (c.seconds * c.rate as f64).round() as usize;
    render_project(exe, bundles, k, &id, c.name, &text, c.rate, frames)
}

/// Renders the project `text` with REAPER (`exe`) on a scratch resource folder,
/// `target/reaper/<id>/` (the project `project/<name>.RPP`), and checks that it ran the fresh
/// bundle at `rate` and that every file is `frames` long.
#[allow(clippy::too_many_arguments)]
fn render_project(
    exe: &Path,
    bundles: &Path,
    k: &Keys,
    id: &str,
    name: &str,
    text: &str,
    rate: u32,
    frames: usize,
) -> Render {
    let dir = target_dir().join("reaper").join(id);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("resources")).unwrap();
    std::fs::create_dir_all(dir.join("project")).unwrap();
    let dir = dir.canonicalize().unwrap();
    let (res, proj) = (dir.join("resources"), dir.join("project"));
    let ini = res.join("reaper.ini");
    std::fs::write(&ini, reaper_ini(bundles, k)).unwrap();
    let rpp = proj.join(format!("{name}.RPP"));
    std::fs::write(&rpp, text).unwrap();
    let log = dir.join("plugin.log");
    let t0 = Instant::now();
    if let Err(e) = run_hidden(exe, &ini, &rpp, &log, RENDER_TIMEOUT) {
        panic!("{id}: {e}; {}", dir.display());
    }
    let out = proj.join("out");
    assert!(
        out.join("Master.wav").is_file(),
        "{id}: REAPER exited without rendering (no {}; `open` reports 0 whatever REAPER's status)",
        out.join("Master.wav").display()
    );
    eprintln!("{id}: rendered in {:.1} s", t0.elapsed().as_secs_f64());
    // the copy that ran: every activation is the fresh bundle's library, at the project's rate
    let lib = bundles.join("OpenRB-338.vst3/Contents/MacOS/OpenRB-338");
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let activations: Vec<(&str, u32)> = text.lines().filter_map(parse_loaded_from).collect();
    assert!(
        !activations.is_empty(),
        "{id}: the plugin was never activated (no activation line in {})",
        log.display()
    );
    for (path, act_rate) in activations {
        assert_eq!(
            Path::new(path).canonicalize().ok().as_deref(),
            Some(lib.as_path()),
            "{id}: REAPER ran another copy of the plugin: {path}"
        );
        assert_eq!(act_rate, rate, "{id}: the activation's rate");
    }
    // REAPER kept the scratch configuration's path, and its scan found one OpenRB-338 (the cache
    // names the file, not its folder)
    let kept = std::fs::read_to_string(&ini).unwrap();
    let key = k.vst_path;
    let line = kept.lines().find(|l| l.starts_with(&format!("{key}=")));
    let want = format!("{key}={}", bundles.display());
    assert_eq!(line, Some(want.as_str()), "{}", ini.display());
    // an entry: a VST cache line `<file>=<time>,<id>,<name>`; since task-351 the file holds
    // five classes, which REAPER 7.86 lists as a shell line `OpenRB_338.vst3=<time>,0,<SHELL>`
    // and a line `OpenRB_338.vst3<<id>=...` per class
    let cache = k.vst_cache;
    let text = std::fs::read_to_string(res.join(cache)).unwrap_or_default();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("OpenRB") || l.starts_with("[OpenRB"))
        .collect();
    let shell = lines
        .iter()
        .filter(|l| l.starts_with("OpenRB_338.vst3=") && l.ends_with(",<SHELL>"))
        .count();
    let classes = lines
        .iter()
        .filter(|l| l.starts_with("OpenRB_338.vst3<"))
        .count();
    assert!(
        shell == 1 && classes == 5 && lines.len() == 6,
        "{id}: {cache} lists {} OpenRB-338 entries: {lines:?}",
        lines.len()
    );
    assert!(
        text.contains("1476801187{EFAB08AFB39D43998A803DC1F84ED3D6,OpenRB-338 (OpenRB-338)"),
        "{id}: the instrument's class in {cache}"
    );
    let mut files = BTreeMap::new();
    for e in std::fs::read_dir(proj.join("out")).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let (file_rate, s) = read_wav(&p);
        assert_eq!(file_rate, rate, "{}", p.display());
        assert_eq!(s.len(), 2 * frames, "{}: the rendered length", p.display());
        files.insert(name, s);
    }
    Render { dir, files }
}

/// The in-process host's call size, and another one the output must not depend on (at 48 kHz
/// and 125 BPM these two give different renders, see `cases::TEMPO`).
const CALL: usize = 64;
const OTHER_CALL: usize = 1024;

/// The host rolling from beat 0 at the case's tempo: its transport at frame `f`.
fn rolling(c: &Case, f: usize) -> HostTransport {
    HostTransport {
        playing: true,
        tempo: Some(c.tempo),
        pos_beats: Some(f as f64 * c.tempo / 60.0 / c.rate as f64),
    }
}

/// What the in-process host got: the Mix and the four buses, interleaved stereo each, and the
/// latency the plugin reported.
struct Played {
    mix: Vec<f32>,
    buses: Vec<Vec<f32>>,
    latency: usize,
}

/// The in-process host as REAPER drives the plugin: `p` activated at the case's rate, rolling
/// from beat 0 ([`rolling`]) in calls of `call` frames, with the MIDI messages `ev` (frame,
/// message), for `frames` frames after the latency. The outputs start at the latency, where
/// REAPER's render starts (it compensates the reported latency).
fn play(c: &Case, p: &OrbParams, call: usize, frames: usize, ev: &[(usize, Message)]) -> Played {
    let rate = c.rate;
    let mut core = instance::core(p, rate);
    let latency = core.latency() as usize;
    let total = frames + latency;
    let values = p.values();
    let (mut l, mut r) = (vec![0f32; total], vec![0f32; total]);
    let mut buses = vec![vec![0f32; total]; 2 * AUX_OUTPUTS];
    let mut pos = 0;
    while pos < total {
        let end = (pos + call).min(total);
        let events: Vec<HostEvent> = ev
            .iter()
            .filter(|e| e.0 >= pos && e.0 < end)
            .map(|e| HostEvent {
                frame: (e.0 - pos) as u32,
                message: e.1,
            })
            .collect();
        let mut it = buses.iter_mut();
        let mut aux: AuxOut = std::array::from_fn(|_| {
            let (bl, br) = (it.next().unwrap(), it.next().unwrap());
            Some([&mut bl[pos..end], &mut br[pos..end]])
        });
        core.process_aux(
            &mut l[pos..end],
            &mut r[pos..end],
            &mut aux,
            &values,
            &rolling(c, pos),
            &events,
        );
        pos = end;
    }
    let inter = |a: &[f32], b: &[f32]| {
        a[latency..]
            .iter()
            .zip(&b[latency..])
            .flat_map(|(&x, &y)| [x, y])
            .collect()
    };
    Played {
        mix: inter(&l, &r),
        buses: buses.chunks(2).map(|p| inter(&p[0], &p[1])).collect(),
        latency,
    }
}

/// The first frame where `a` and `b` differ by more than `tol`, the count of such frames and
/// the largest difference.
fn diff(a: &[f32], b: &[f32], tol: f32) -> (Option<usize>, usize, f32) {
    assert_eq!(a.len(), b.len());
    let mut first = None;
    let mut count = 0;
    let mut max = 0f32;
    for i in (0..a.len()).step_by(2) {
        let d = (a[i] - b[i]).abs().max((a[i + 1] - b[i + 1]).abs());
        max = max.max(d);
        if d > tol {
            count += 1;
            first.get_or_insert(i / 2);
        }
    }
    (first, count, max)
}

/// What a comparison lets differ from bit-identical; only the device outputs' tracks need it.
#[derive(Clone, Copy)]
struct Allow {
    /// REAPER's 0 for a sample of the plugin's below [`FLUSHED`] (REAPER 7.86's VST3 host).
    flush: bool,
}

/// Bit for bit.
const EXACT: Allow = Allow { flush: false };

/// Asserts `got` (REAPER's) is `want` (the in-process host's) bit for bit, except what `allow`
/// lets differ.
fn same(what: &str, got: &[f32], want: &[f32], allow: Allow) {
    assert_eq!(got.len(), want.len(), "{what}: the length");
    let bad = got.iter().zip(want).position(|(&g, &w)| {
        g.to_bits() != w.to_bits() && !(allow.flush && g.to_bits() == 0 && w.abs() < FLUSHED)
    });
    if let Some(i) = bad {
        panic!(
            "{what}: first difference at frame {} ({} against {}); {:?}",
            i / 2,
            got[i],
            want[i],
            diff(got, want, 0.0)
        );
    }
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Checks one render against the in-process host: the same samples, then the case's own
/// comparison.
fn check(c: &Case, f: Format, r: &Render) {
    let id = format!("{}.{}", c.name, f.ext());
    let frames = (c.seconds * c.rate as f64).round() as usize;
    let p = cases::instance(c);
    let (ev, end) = cases::notes(c, &p);
    let host = play(c, &p, CALL, frames, &ev);
    // the in-process render does not depend on the host's call size, so neither does the
    // comparison on how REAPER splits its calls ([`cases::TEMPO`])
    let other = play(c, &p, OTHER_CALL, frames, &ev);
    same(
        &format!("{id} in-process calls"),
        &other.mix,
        &host.mix,
        EXACT,
    );
    let master = r.get("Master");
    assert!(peak(master) > 0.05, "{id}: the render plays");
    // REAPER drives the plugin as the in-process host: the state, the activation, the MIDI at
    // its frames, the transport, the latency compensation
    same(&format!("{id} Master"), master, &host.mix, EXACT);
    eprintln!(
        "{id}: equal to the in-process host (latency {})",
        host.latency
    );
    if c.orphan.is_some() {
        // task-258: the orphan note holds the gate open (every clip note slides) until the
        // clip lets its key go; after that the 303 closes the gate at each note-off, so the
        // item's tail is silent once the last note's release is over (before the fix the
        // orphan held the gate to the end of the render)
        let clips = end - (cases::TAIL * c.rate as f64).round() as usize;
        let from = clips + c.rate as usize / 2;
        let tail = peak(&master[2 * from..2 * end]);
        eprintln!("{id}: the tail's peak, frames {from}..{end}: {tail}");
        assert!(
            tail < 1e-3,
            "{id}: the 303 still sounds after the clips ({tail})"
        );
        let during = peak(&master[..2 * clips]);
        assert!(during > 0.05, "{id}: the clips play ({during})");
    } else if let Some((_, timing)) = c.clip {
        // orb-player's pattern-mode render through the same process side, the host rolling
        // from beat 0; compared up to the block where the pattern starts its third loop, which
        // the clip does not have
        let pattern = cases::instance(c);
        pattern.set_mode(Mode::Latch);
        let pat = play(c, &pattern, CALL, frames, &[]);
        let ticks = (end as u64 * 192 / cases::ppq(c) as u64) as u32;
        let until = cases::pattern_frame(c, ticks);
        let d = diff(&master[..2 * until], &pat.mix[..2 * until], LSB);
        eprintln!("{id}: against the pattern, frames 0..{until}: {d:?}");
        let tol = match timing {
            Timing::Clip => CLIP_CEILING.iter().find(|g| g.0 == c.name).unwrap().1,
            Timing::Aligned => LSB,
        };
        assert!(
            d.2 <= tol,
            "{id}: against the pattern, frames 0..{until}: {d:?}, tolerance {tol}"
        );
    }
    if c.routed {
        for (name, k) in cases::tracks(c) {
            let stem = r.get(name);
            // the device tracks play; the drum tracks that sound are listed below
            if k < 4 {
                assert!(peak(stem) > 0.1, "{id}: the {name} track plays");
            }
            // the VST3 host flushes tiny samples ([`Allow`])
            let allow = Allow {
                flush: f == Format::Vst3,
            };
            same(&format!("{id} {name}"), stem, &host.buses[k], allow);
        }
        eprintln!(
            "{id}: each of the {} tracks equal to its bus",
            cases::tracks(c).len()
        );
    }
    if c.drums {
        // the drum tracks that sound (they equal the in-process buses above); the unchecked
        // drums are among them
        let sounding: Vec<_> = cases::tracks(c)
            .into_iter()
            .filter(|&(name, k)| k >= 4 && peak(r.get(name)) > 0.01)
            .map(|(name, _)| name)
            .collect();
        eprintln!("{id}: the drum tracks that sound: {sounding:?}");
        for need in DRUMS_PLAY {
            assert!(sounding.contains(&need), "{id}: the {need} track plays");
        }
        for off in c.off.iter().filter(|o| !o.starts_with("mix.")) {
            let name = cases::OUTPUT_NAMES[routing_bus(off)];
            assert!(sounding.contains(&name), "{id}: the unchecked {name} plays");
        }
    }
}

#[test]
fn reaper_renders_as_the_plugin_plays_in_process() {
    let Some(exe) = std::env::var_os("ORB_REAPER").filter(|v| !v.is_empty()) else {
        eprintln!("skipped: set ORB_REAPER to the REAPER executable to run the REAPER renders");
        return;
    };
    let Some(k) = keys() else {
        eprintln!("skipped: the REAPER render test knows REAPER's settings on macOS only");
        return;
    };
    let exe = PathBuf::from(exe);
    let bundles = bundles();
    let mut masters = BTreeMap::new();
    let mut stems = BTreeMap::new();
    for c in &CASES {
        for f in Format::ALL {
            let r = render(&exe, &bundles, &k, c, f);
            check(c, f, &r);
            masters.insert((c.name, f.ext()), r.get("Master").to_vec());
            if c.drums {
                stems.insert((c.name, f.ext()), r.files);
            }
        }
    }
    // the Mix does not change when the device outputs are routed (task-256)
    for f in Format::ALL {
        same(
            &format!("outputs_routed.{} Master against unrouted", f.ext()),
            &masters[&("outputs_routed", f.ext())],
            &masters[&("outputs_unrouted", f.ext())],
            EXACT,
        );
    }
    for f in Format::ALL {
        routing_cases(f, &masters, &stems);
    }
    // a limitation pin, not a matching case: REAPER 7.86's command-line render ignores the
    // looped selection and renders the linear timeline, bit-identical to the unlooped project.
    // This fails once REAPER loops; then a looped host belongs here (task-264)
    for f in Format::ALL {
        same(
            &format!(
                "loop_ignored.{} against the unlooped project (does REAPER loop now? task-264)",
                f.ext()
            ),
            &masters[&("loop_ignored", f.ext())][..2 * 4 * 44_100],
            &masters[&("outputs_unrouted", f.ext())],
            EXACT,
        );
    }
}

/// The drum outputs and the routing cases against each other (task-305), each already equal to
/// the in-process host ([`check`]): routing the drum outputs does not change the Mix, a device
/// out of Mix-L/R changes the Mix and no output, and a drum out of its machine's bus changes the
/// Mix and its machine's output only, the drum's own output carrying it all the same.
fn routing_cases(
    f: Format,
    masters: &BTreeMap<(&str, &str), Vec<f32>>,
    stems: &BTreeMap<(&str, &str), BTreeMap<String, Vec<f32>>>,
) {
    let ext = f.ext();
    // the VST3 host flushes tiny samples ([`Allow`])
    let allow = Allow {
        flush: f == Format::Vst3,
    };
    let master = |n: &'static str| &masters[&(n, ext)];
    let all = &stems[&("outputs_drums", ext)];
    // the drum outputs on tracks of their own do not change the Mix (the four device outputs
    // are task-256's case)
    same(
        &format!("outputs_drums.{ext} Master against unrouted"),
        master("outputs_drums"),
        master("outputs_unrouted"),
        EXACT,
    );
    let differs = |what: &str, a: &[f32], b: &[f32]| {
        assert!(diff(a, b, LSB).1 > 0, "{what}: expected a difference");
    };
    // 808 out of Mix-L/R: every output as with all checked (the tap is before the level), the
    // Mix not, and the 808's delay send (send 100) still reaches it: with the send off the Mix
    // is another
    let c = cases::case("routing_device");
    let dev = &stems[&("routing_device", ext)];
    for (name, _) in cases::tracks(c) {
        same(
            &format!("routing_device.{ext} {name} against all checked"),
            &dev[name],
            &all[name],
            allow,
        );
    }
    differs(
        "routing_device Master against all checked",
        master("routing_device"),
        master("outputs_drums"),
    );
    let p = cases::instance(c);
    let frames = (c.seconds * c.rate as f64).round() as usize;
    let sent = play(c, &p, CALL, frames, &[]);
    cases::set(&p, "d0c20", 0);
    let unsent = play(c, &p, CALL, frames, &[]);
    differs("the 808's delay send", &sent.mix, &unsent.mix);
    eprintln!("routing_device.{ext}: the delay send is in the Mix");
    // 808 BD and 909 CP out of their buses: their own outputs as with all checked, the other
    // outputs too except their machines'
    let dr = &stems[&("routing_drums", ext)];
    let c = cases::case("routing_drums");
    for (name, _) in cases::tracks(c) {
        let machine = name == "808" || name == "909";
        let what = format!("routing_drums.{ext} {name} against all checked");
        if machine {
            differs(&what, &dr[name], &all[name]);
        } else {
            same(&what, &dr[name], &all[name], allow);
        }
    }
    differs(
        "routing_drums Master against all checked",
        master("routing_drums"),
        master("outputs_drums"),
    );
    eprintln!("routing_drums.{ext}: the 808 BD and 909 CP are out of the Mix and their machines");
}

/// The timeout path: a REAPER that does not finish (an unreadable project leaves it waiting)
/// fails the run, and the REAPER it started, found by its scratch configuration, is gone.
#[test]
fn a_hung_reaper_is_killed_and_fails_the_run() {
    let Some(exe) = std::env::var_os("ORB_REAPER").filter(|v| !v.is_empty()) else {
        eprintln!("skipped: set ORB_REAPER to the REAPER executable to run the REAPER renders");
        return;
    };
    let Some(k) = keys() else {
        eprintln!("skipped: the REAPER render test knows REAPER's settings on macOS only");
        return;
    };
    let dir = target_dir().join("reaper/timeout");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("resources")).unwrap();
    let dir = dir.canonicalize().unwrap();
    let ini = dir.join("resources/reaper.ini");
    std::fs::write(&ini, reaper_ini(&dir, &k)).unwrap();
    let rpp = dir.join("garbage.RPP");
    std::fs::write(&rpp, "not a project\n").unwrap();
    let t0 = Instant::now();
    let err = run_hidden(
        Path::new(&exe),
        &ini,
        &rpp,
        &dir.join("plugin.log"),
        Duration::from_secs(15),
    )
    .expect_err("the garbage project does not render");
    eprintln!(
        "hung REAPER: {err} after {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    assert!(err.contains("did not finish"), "{err}");
    assert!(!dir.join("out").exists(), "nothing rendered");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        find_reapers(&ini).is_empty(),
        "the REAPER of {} is still running",
        ini.display()
    );
}

/// task-351's test songs (`tests/songs/fx_chain`).
const CHAIN_SONGS: [&str; 3] = ["fx_inserts", "fx_delay", "fx_master_comp"];

/// The per-bar limits of the rebuilt chain's difference from `orb render` (task-351, measured
/// in REAPER 7.86, docs/plugin.md 14.3): the largest bars are fx_inserts' bar 1 (RMS 0.0061,
/// the PCF plugin settled longer than the instrument's PCF) and bar 3 (peak 0.254, the effects'
/// 16-block update at another phase than ReBirth's when a setting changes); a chain that is
/// wrong (REAPER's default pan law, an effect missing, the master's Compressor not linked) is
/// 0.007 to 0.15 RMS.
const CHAIN_RMS: f32 = 0.01;
const CHAIN_PEAK: f32 = 0.3;

/// The difference of two interleaved stereo signals over `bar`-frame bars: per bar, the peak
/// and the RMS of the difference (both channels).
fn per_bar(got: &[f32], want: &[f32], bar: usize) -> Vec<(f32, f32)> {
    let n = got.len().min(want.len()) / 2;
    (0..n.div_ceil(bar))
        .map(|b| {
            let (a, e) = (b * bar, ((b + 1) * bar).min(n));
            let mut peak = 0f32;
            let mut sum = 0f64;
            for i in 2 * a..2 * e {
                let d = got[i] - want[i];
                peak = peak.max(d.abs());
                sum += (d as f64) * (d as f64);
            }
            (peak, (sum / (2 * (e - a)) as f64).sqrt() as f32)
        })
        .collect()
}

/// task-351: each test song as a REAPER project that rebuilds ReBirth's mixer and effects from
/// the instrument's per-device outputs and the effect plugins (`tools/reaper_chain.py`,
/// `tests/reaper/chain.rs`), rendered by REAPER and compared with `orb render --idle-blocks 256`
/// of the song (the instrument settles 256 blocks), per bar, within [`CHAIN_RMS`] and
/// [`CHAIN_PEAK`] (`docs/plugin.md` section 14).
#[test]
fn reaper_rebuilds_the_mixer_and_effects() {
    let Some(exe) = std::env::var_os("ORB_REAPER").filter(|v| !v.is_empty()) else {
        eprintln!("skipped: set ORB_REAPER to the REAPER executable to run the REAPER renders");
        return;
    };
    let Some(k) = keys() else {
        eprintln!("skipped: the REAPER render test knows REAPER's settings on macOS only");
        return;
    };
    let exe = PathBuf::from(exe);
    let bundles = bundles();
    let mut renderer = orb_cli::render::Renderer::new(Default::default());
    let mut bad = Vec::new();
    for name in CHAIN_SONGS {
        let path = cases::crate_dir().join(format!("../../tests/songs/fx_chain/songs/{name}.rbs"));
        let bytes = std::fs::read(&path).unwrap();
        let p = chain::project(&bytes, false).unwrap();
        let id = format!("chain.{name}");
        let r = render_project(&exe, &bundles, &k, &id, name, &p.rpp, chain::RATE, p.frames);
        let song = instance::parse_song(&bytes).unwrap();
        let want: Vec<f32> = renderer
            .render(name, &song, chain::IDLE_BLOCKS)
            .unwrap()
            .iter()
            .map(|&s| s as f32 / 32768.0)
            .collect();
        let got = r.get("Master");
        assert_eq!(got.len(), want.len(), "{name}: the length");
        let bar = (chain::RATE as f64 * 240.0 / p.tempo).round() as usize;
        for (b, (pk, rms)) in per_bar(got, &want, bar).into_iter().enumerate() {
            eprintln!("{name}: bar {}: peak {pk:.5} rms {rms:.6}", b + 1);
            if rms > CHAIN_RMS || pk > CHAIN_PEAK {
                bad.push(format!("{name} bar {}: peak {pk} rms {rms}", b + 1));
            }
        }
        eprintln!(
            "{name}: the export's peak {:.4}, REAPER's {:.4}",
            peak(&want),
            peak(got)
        );
    }
    assert!(
        bad.is_empty(),
        "bars beyond rms {CHAIN_RMS} or peak {CHAIN_PEAK}: {bad:?}"
    );
}

/// The chain projects (task-351) are made without REAPER: each test song gives a project with
/// the instrument, four device tracks with the inserts in ReBirth's order, one Delay on a bus
/// with a post-fader send from each device track, and the master compressor; the gains' volume
/// and pan give the sides back under REAPER's balance.
#[test]
fn the_chain_projects_are_made() {
    for name in CHAIN_SONGS {
        let path = cases::crate_dir().join(format!("../../tests/songs/fx_chain/songs/{name}.rbs"));
        let p = chain::project(&std::fs::read(&path).unwrap(), false).unwrap();
        assert_eq!(p.frames, 4 * 88_200, "{name}: 4 bars at 120 BPM");
        let count = |s: &str| p.rpp.matches(s).count();
        assert_eq!(count("<TRACK\n"), 6, "{name}");
        assert_eq!(count("VST3i: OpenRB-338 (OpenRB-338)"), 1, "{name}");
        for (fx, n) in [
            ("Distortion", 4),
            ("PCF", 4),
            ("Delay", 1),
            ("Compressor", 5),
        ] {
            assert_eq!(count(&format!("VST3: OpenRB-338 {fx} ")), n, "{name}: {fx}");
        }
        // the send bus: the four device tracks (1..4) send to it after their fader and pan
        let bus = &p.rpp[p.rpp.find("NAME \"Delay\"").unwrap()..];
        for t in 1..=4 {
            assert!(
                bus.contains(&format!("AUXRECV {t} 0 ")),
                "{name}: the send of track {t}"
            );
        }
        assert!(
            bus.find("VST3: OpenRB-338 Delay ").is_some(),
            "{name}: the bus's Delay"
        );
        // in the first device track (the master's compressor comes before the tracks)
        let track = &p.rpp[p.rpp.find("NAME \"303-1\"").unwrap()..];
        let order: Vec<usize> = ["Distortion", "PCF", "Compressor"]
            .iter()
            .map(|fx| track.find(&format!("VST3: OpenRB-338 {fx} ")).unwrap())
            .collect();
        assert!(order.is_sorted(), "{name}: the inserts' order");
        assert!(p.rpp.contains("PANMODE 0\n") && p.rpp.contains("PANLAW 1\n"));
    }
    // REAPER 3.x balance: the far side is scaled by 1 - |pan|
    for g in [[0.3f32, 0.1], [0.1, 0.3], [0.2, 0.2]] {
        let (v, pan) = chain::volume_pan(g);
        let (l, r) = if pan < 0.0 {
            (v, v * (1.0 + pan))
        } else {
            (v * (1.0 - pan), v)
        };
        assert!(
            (l - g[0] as f64).abs() < 1e-9 && (r - g[1] as f64).abs() < 1e-9,
            "{g:?}"
        );
    }
}

/// A float32 stereo WAV of `x` (both sides) at `rate`.
fn write_wav(path: &Path, rate: u32, x: &[f32]) {
    let data = (x.len() * 8) as u32;
    let mut d = Vec::new();
    d.extend(b"RIFF");
    d.extend((36 + data).to_le_bytes());
    d.extend(b"WAVEfmt ");
    d.extend(16u32.to_le_bytes());
    d.extend(3u16.to_le_bytes());
    d.extend(2u16.to_le_bytes());
    d.extend(rate.to_le_bytes());
    d.extend((rate * 8).to_le_bytes());
    d.extend(8u16.to_le_bytes());
    d.extend(32u16.to_le_bytes());
    d.extend(b"data");
    d.extend(data.to_le_bytes());
    for v in x {
        d.extend(v.to_le_bytes());
        d.extend(v.to_le_bytes());
    }
    std::fs::write(path, d).unwrap();
}

/// task-351, the user's check of 2026-12-02 (the PCF inaudible in their REAPER at 48 kHz): at
/// 44.1 and 48 kHz each effect plugin on a track that plays a saw (a WAV item, REAPER's
/// 512-frame blocks, the transport rolling from 0 at 120 BPM) gives what the plugin's process
/// side gives in-process driven the same way, and changes the saw: the PCF at its defaults and
/// with its knobs moved, the distortion, the delay and the compressor (stereo-linked too).
#[test]
fn reaper_runs_the_effects_at_each_rate() {
    use orb_plugin::fx::{Effect, FxCore, FxShared};
    let Some(exe) = std::env::var_os("ORB_REAPER").filter(|v| !v.is_empty()) else {
        eprintln!("skipped: set ORB_REAPER to the REAPER executable to run the REAPER renders");
        return;
    };
    let Some(k) = keys() else {
        eprintln!("skipped: the REAPER render test knows REAPER's settings on macOS only");
        return;
    };
    let exe = PathBuf::from(exe);
    let bundles = bundles();
    let defaults =
        |e: Effect| -> Vec<i32> { e.params().iter().map(|f| f.spec.default as i32).collect() };
    let set = |e: Effect, mut v: Vec<i32>, edits: &[(&str, i32)]| -> Vec<i32> {
        for (id, x) in edits {
            let i = e.params().iter().position(|f| f.id == *id).unwrap();
            v[i] = *x;
        }
        v
    };
    let cases: Vec<(&str, Effect, Vec<i32>)> = vec![
        ("pcf_default", Effect::Pcf, defaults(Effect::Pcf)),
        (
            "pcf_moved",
            Effect::Pcf,
            set(
                Effect::Pcf,
                defaults(Effect::Pcf),
                &[
                    ("pcf.frequency", 0),
                    ("pcf.amount", 127),
                    ("pcf.decay", 127),
                    ("pcf.resonance", 72),
                ],
            ),
        ),
        ("dist", Effect::Distortion, defaults(Effect::Distortion)),
        ("delay", Effect::Delay, defaults(Effect::Delay)),
        ("comp", Effect::Compressor, defaults(Effect::Compressor)),
        (
            "comp_linked",
            Effect::Compressor,
            set(
                Effect::Compressor,
                defaults(Effect::Compressor),
                &[("comp.link", 1)],
            ),
        ),
    ];
    let dir = target_dir().join("reaper");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let secs = 3usize;
    let mut bad = Vec::new();
    // each case's loudness over 50 ms windows, by rate
    let mut loudness: BTreeMap<(u32, &str), Vec<f64>> = BTreeMap::new();
    for rate in [44_100u32, 48_000] {
        let n = rate as usize * secs;
        // a 110 Hz saw with a slow swell, loud enough for the compressor
        let period = rate as f32 / 110.0;
        let saw: Vec<f32> = (0..n)
            .map(|i| {
                let s = (i as f32 % period) / period * 2.0 - 1.0;
                s * (0.3 + 0.5 * (i as f32 / rate as f32 * 1.3).sin().abs())
            })
            .collect();
        let wav = dir.join(format!("saw_{rate}.wav"));
        write_wav(&wav, rate, &saw);
        let item = format!(
            "    <ITEM\n      POSITION 0\n      LENGTH {secs}\n      <SOURCE WAVE\n        \
             FILE \"{}\"\n      >\n    >\n",
            wav.display()
        );
        let mut tracks = String::new();
        // the dry track first, then a track per case
        type Track<'a> = (&'a str, Option<(Effect, &'a Vec<i32>)>);
        let mut all: Vec<Track> = vec![("dry", None)];
        all.extend(cases.iter().map(|(name, e, v)| (*name, Some((*e, v)))));
        for (name, fx) in &all {
            tracks.push_str(&format!(
                "  <TRACK\n    NAME \"{name}\"\n    SEL 1\n    NCHAN 2\n"
            ));
            if let Some((e, v)) = fx {
                let mut b = chain::effect_state(*e, v);
                b.push_str("      WAK 0 0\n");
                tracks.push_str(&chain::fx_chain("FXCHAIN", &[b]));
            }
            tracks.push_str(&item);
            tracks.push_str("  >\n");
        }
        let rpp = format!(
            "<REAPER_PROJECT 0.1 \"7.86/macOS-arm64\" 0\n  SAMPLERATE {rate} 1 0\n  \
             TEMPO 120 4 4\n  \
             RENDER_FILE \"out\"\n  RENDER_PATTERN \"$track\"\n  RENDER_FMT 0 2 {rate}\n  \
             RENDER_1X 0\n  RENDER_RANGE 0 0 {secs} 0 0\n  RENDER_RESAMPLE 3 0 1\n  \
             RENDER_ADDTOPROJ 0\n  RENDER_STEMS 1\n  RENDER_DITHER 0\n  <RENDER_CFG\n    \
             ZXZhdyAAAA==\n  >\n{tracks}>\n"
        );
        let id = format!("rates.{rate}");
        let r = render_project(&exe, &bundles, &k, &id, "rates", &rpp, rate, n);
        let dry = r.get("dry");
        for (name, e, v) in &cases {
            let got = r.get(name);
            // in-process: REAPER's 512-frame calls, rolling from 0 at 120 BPM
            let mut values = [0i32; orb_plugin::fx::MAX_PARAMS];
            values[..v.len()].copy_from_slice(v);
            let mut core = FxCore::new(*e, rate, &values, Arc::new(FxShared::default()));
            let (mut l, mut rr) = (saw.clone(), saw.clone());
            let mut pos = 0;
            while pos < n {
                let end = (pos + 512).min(n);
                let t = HostTransport {
                    playing: true,
                    tempo: Some(120.0),
                    pos_beats: Some(pos as f64 * 2.0 / rate as f64),
                };
                core.process(&mut l[pos..end], &mut rr[pos..end], &values, &t);
                pos = end;
            }
            let want: Vec<f32> = l.iter().zip(&rr).flat_map(|(a, b)| [*a, *b]).collect();
            // REAPER compensates the reported latency: its frame j is the plugin's j + latency
            let lat = core.latency() as usize;
            let worst = got[..2 * (n - lat)]
                .iter()
                .zip(&want[2 * lat..])
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            // the effect changes the saw: the difference from the dry track against the dry
            let (mut d2, mut p2) = (0f64, 0f64);
            for j in (rate as usize / 2)..n - lat {
                let x = dry[2 * j] as f64;
                d2 += (got[2 * j] as f64 - x).powi(2);
                p2 += x * x;
            }
            let change = (d2 / p2).sqrt();
            let w = rate as usize / 20;
            let env = (10..(n - lat) / w)
                .map(|k| {
                    let s = &got[2 * k * w..2 * (k + 1) * w];
                    (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len() as f64).sqrt()
                })
                .collect();
            loudness.insert((rate, name), env);
            eprintln!(
                "{rate} {name}: latency {lat}, against in-process {worst:e}, change {change:.3}"
            );
            if worst > 1e-6 || change < 0.05 {
                bad.push(format!("{rate} {name}: {worst:e}, change {change}"));
            }
        }
    }
    // the same effect at both rates: the loudness follows (the PCF's clock at the host's
    // position, which ran at 44100/48000 of it at 48 kHz before the fix)
    for (name, _, _) in &cases {
        let (a, b) = (&loudness[&(44_100, *name)], &loudness[&(48_000, *name)]);
        let c = correlation(a, b);
        eprintln!("{name}: the loudness at 48 kHz against 44.1 kHz: correlation {c:.4}");
        if c < 0.95 {
            bad.push(format!("{name}: the loudness's correlation {c}"));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// The correlation of two series over their common length.
fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let ma = a.iter().sum::<f64>() / n as f64;
    let mb = b.iter().sum::<f64>() / n as f64;
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma).powi(2);
        sbb += (y - mb).powi(2);
    }
    sab / (saa * sbb).sqrt()
}
