//! `orb play` runs `orb-play` from orb's own folder (task-296): the arguments are passed on
//! unchanged, the standard streams are inherited and the exit code is returned; without orb-play
//! there, the error names the path looked for and the exit code is 3. The orb-play is a stub
//! (compiled from `tests/common/play_stub.rs`) next to a copy of the orb binary, in a temporary
//! folder.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, OnceLock};

const SUFFIX: &str = std::env::consts::EXE_SUFFIX;

/// Held while a test copies an executable or starts a process. On Linux, `exec` of a file
/// fails with ETXTBSY (`Text file busy`) while any process holds it open for writing: a thread
/// in `std::fs::copy` holds the new executable's write descriptor, and a child another thread
/// forks at that moment inherits it until its own `exec`. One lock around every copy and
/// every spawn, the stub's build included, leaves no such window.
fn exclusive() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `cmd` to the end with the lock held; retries a few times on ETXTBSY anyway, in case a
/// process started outside this file (cargo's own) holds a descriptor.
fn output(cmd: &mut Command) -> Output {
    let _guard = exclusive();
    for _ in 0..20 {
        match cmd.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            r => return r.unwrap(),
        }
    }
    cmd.output().unwrap()
}

/// The stub, compiled once per test process with `rustc` from `common/play_stub.rs` into a
/// folder of its own. The first call spawns `rustc`, so call it only while holding
/// `exclusive()`, like every other copy and spawn in this file.
fn stub() -> &'static Path {
    static STUB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &STUB
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let out = dir.path().join(format!("play_stub{SUFFIX}"));
            let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/play_stub.rs");
            let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let status = Command::new(rustc)
                .arg("--edition=2024")
                .arg("-o")
                .arg(&out)
                .arg(src)
                .status()
                .unwrap();
            assert!(status.success(), "rustc failed on play_stub.rs");
            (dir, out)
        })
        .1
}

/// A folder with a copy of `orb`, and with the stub as `orb-play` when `with_play`.
fn folder(with_play: bool) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let orb = dir.path().join(format!("orb{SUFFIX}"));
    let _guard = exclusive();
    std::fs::copy(env!("CARGO_BIN_EXE_orb"), &orb).unwrap();
    if with_play {
        std::fs::copy(stub(), dir.path().join(format!("orb-play{SUFFIX}"))).unwrap();
    }
    (dir, orb)
}

fn run(orb: &Path, args: &[&str]) -> Output {
    output(Command::new(orb).arg("play").args(args))
}

#[test]
fn runs_orb_play_with_the_arguments_and_returns_its_exit_code() {
    let (_dir, orb) = folder(true);
    let args = [
        "song.rbs",
        "--bar",
        "3",
        "--standard-kit",
        "--seconds",
        "1.5",
        "--exit",
        "7",
    ];
    let out = run(&orb, &args);
    assert_eq!(out.status.code(), Some(7));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().collect::<Vec<_>>(), args);
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "stub-stderr\n");
}

#[test]
fn passes_help_after_the_song_and_returns_zero() {
    let (_dir, orb) = folder(true);
    let out = run(&orb, &["song.rbs", "--help"]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().collect::<Vec<_>>(), ["song.rbs", "--help"]);
}

#[test]
fn missing_orb_play_names_the_path_and_exits_3() {
    let (dir, orb) = folder(false);
    let out = run(&orb, &["song.rbs"]);
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8(out.stderr).unwrap();
    let want = dir
        .path()
        .canonicalize()
        .unwrap()
        .join(format!("orb-play{SUFFIX}"));
    assert!(
        err.contains("orb play needs orb-play next to orb")
            && err.contains(&format!("{} not found", want.display())),
        "{err}"
    );
}

#[test]
fn does_not_look_on_path() {
    let (_dir, orb) = folder(false);
    let other = tempfile::tempdir().unwrap();
    {
        let _guard = exclusive();
        std::fs::copy(stub(), other.path().join(format!("orb-play{SUFFIX}"))).unwrap();
    }
    let out = output(
        Command::new(&orb)
            .env("PATH", other.path())
            .args(["play", "song.rbs"]),
    );
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn help_says_it_runs_orb_play() {
    let (_dir, orb) = folder(false);
    let out = output(Command::new(&orb).args(["play", "--help"]));
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().contains("orb-play"));
}
