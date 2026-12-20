//! `orb-play`'s argument and song errors, which end before any audio output is opened (the
//! exit codes `orb play` had: 1 for a song that does not load, 2 for a usage error).

use std::process::{Command, Output};

fn play(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_orb-play"))
        .args(args)
        .output()
        .unwrap()
}

fn song() -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.join("tests/songs/diag/songs/303_saw_lowcut.rbs")
        .display()
        .to_string()
}

#[test]
fn nonpositive_seconds_is_a_usage_error() {
    let out = play(&[&song(), "--seconds", "0"]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("--seconds 0: expected a positive number"),
        "{err}"
    );
}

#[test]
fn bar_past_the_last_is_a_usage_error() {
    let out = play(&[&song(), "--bar", "100000"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("past the last bar")
    );
}

#[test]
fn missing_song_exits_1() {
    let out = play(&["no-such-song.rbs"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .starts_with("orb: error: ")
    );
}

#[test]
fn no_arguments_is_a_usage_error() {
    assert_eq!(play(&[]).status.code(), Some(2));
}

#[test]
fn rb20ful_is_an_unknown_option() {
    let out = play(&[&song(), "--rb20ful", "RB20FUL.DAT"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8(out.stderr).unwrap().contains("--rb20ful"));
}
