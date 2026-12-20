//! A virtual MIDI input for checking OpenRB-338's MIDI input by hand (task-373) on a machine
//! without MIDI hardware: it creates the MIDI source "OpenRB-338 Test" (macOS CoreMIDI, Linux
//! ALSA; Windows has no virtual ports), and plays Standard Mapping messages on it while it runs.
//!
//! `cargo run -p orb-player --example midi_source [synth] [CHANNEL]` (CHANNEL 1..16, default 1).
//!
//! - Without `synth`, each second it sends, on that channel: the 303-1's Cutoff (CC 25) up and down
//!   in steps, every fourth second the Delay's on switch (note 75), and the 808's pattern A1..A8
//!   (notes 43..50) in turn. Ctrl+C ends it; the source disappears with it.
//! - With `synth` (task-189), it plays one Program Synth sequence slowly, then ends:
//!   [`orb_player::midi::PROGRAM_SYNTH_DEMO`] (Program Synth from Keyboard, the 303-1's steps 1..4
//!   made notes and set to C, D#, G and the high C in pitch mode, then the 808's BD on steps 1, 5,
//!   9 and 13), each note held 300 ms, one a second. Run it with the 303-1's pattern cleared (its
//!   Clear button) and the 808's BD steps off (File > New: the template has none), then press Play.
//!   A second run toggles the notes and the steps off again.

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn main() {
    use std::time::Duration;

    use midir::os::unix::VirtualOutput;

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let synth = args.first().is_some_and(|a| a == "synth");
    if synth {
        args.remove(0);
    }
    let channel: u8 = args
        .first()
        .map(|a| a.parse().expect("a channel 1..16"))
        .unwrap_or(1);
    assert!((1..=16).contains(&channel), "a channel 1..16");
    let ch = channel - 1;
    let out = midir::MidiOutput::new("OpenRB-338 Test").expect("MIDI output");
    let mut port = out
        .create_virtual("OpenRB-338 Test")
        .expect("the virtual source");
    if synth {
        println!(
            "the source \"OpenRB-338 Test\" plays a Program Synth sequence on channel \
             {channel}"
        );
        println!(
            "Start from a cleared 303-1 pattern: Note/Pause, Accent and the drum steps are \
             toggles, so a second run turns them back off."
        );
        // give the app a moment to open the new source (it lists the inputs once a second)
        std::thread::sleep(Duration::from_secs(2));
        for (note, what) in orb_player::midi::PROGRAM_SYNTH_DEMO {
            port.send(&[0x90 | ch, note, 100]).expect("send");
            // the 303's buttons show pressed while the note is held
            std::thread::sleep(Duration::from_millis(300));
            port.send(&[0x80 | ch, note, 0]).expect("send");
            println!("note {note}: {what}");
            std::thread::sleep(Duration::from_millis(700));
        }
        // the app sees the source go away a second later
        std::thread::sleep(Duration::from_millis(500));
        return;
    }
    println!("the source \"OpenRB-338 Test\" plays on channel {channel}; Ctrl+C ends it");
    let mut k = 0u32;
    loop {
        let cutoff = ((k * 16) % 254).abs_diff(127) as u8;
        port.send(&[0xB0 | ch, 25, cutoff]).expect("send");
        let pattern = 43 + (k % 8) as u8;
        port.send(&[0x90 | ch, pattern, 100]).expect("send");
        port.send(&[0x80 | ch, pattern, 0]).expect("send");
        if k % 4 == 3 {
            port.send(&[0x90 | ch, 75, 100]).expect("send");
            port.send(&[0x80 | ch, 75, 0]).expect("send");
        }
        println!("cutoff {cutoff}, 808 pattern A{}", k % 8 + 1);
        std::thread::sleep(Duration::from_secs(1));
        k = k.wrapping_add(1);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn main() {
    eprintln!("no virtual MIDI ports on this system: use loopMIDI or a MIDI device");
}
