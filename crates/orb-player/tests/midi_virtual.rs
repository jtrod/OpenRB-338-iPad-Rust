//! The MIDI input through the platform's own MIDI system (task-373): a virtual source made
//! with midir, listed and opened by `midi_in::MidiIn` on the midir back end, its messages
//! drained, and its disappearance seen as a gone named input. macOS and Linux only (Windows has
//! no virtual ports). Ignored by default: CI runners may have no MIDI server (CoreMIDI, the ALSA
//! sequencer). `cargo test -p orb-player --test midi_virtual -- --ignored`.

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
#[ignore = "needs the system's MIDI server"]
fn a_virtual_source_is_listed_opened_and_heard() {
    use std::time::{Duration, Instant};

    use midir::os::unix::VirtualOutput;
    use orb_player::midi_in::midir_backend::Midir;
    use orb_player::midi_in::{Device, Event, MidiIn};

    let name = format!("orb test {}", std::process::id());
    let out = midir::MidiOutput::new("orb test").unwrap();
    let mut port = out.create_virtual(&name).unwrap();
    let (mut m, ev) = MidiIn::new(
        Box::new(Midir::new().unwrap()),
        Device::Named(name.clone()),
        None,
    );
    assert!(ev.is_empty(), "{ev:?}");
    assert_eq!(m.open_names(), [name.as_str()]);
    port.send(&[0xB0, 25, 100]).unwrap();
    port.send(&[0x90, 75, 100]).unwrap();
    let mut got = Vec::new();
    let t = Instant::now();
    while got.len() < 2 && t.elapsed() < Duration::from_secs(5) {
        m.drain(&mut got);
        std::thread::sleep(Duration::from_millis(10));
    }
    let bytes: Vec<&[u8]> = got.iter().map(|p| p.bytes()).collect();
    assert_eq!(bytes, [&[0xB0, 25, 100][..], &[0x90, 75, 100][..]]);
    // the source goes away: Any, with the warning
    drop(port);
    let t = Instant::now();
    let mut ev = Vec::new();
    while ev.is_empty() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
        ev = m.scan(Instant::now());
    }
    assert!(
        matches!(&ev[..], [Event::Switched(Device::Any, _)]),
        "{ev:?}"
    );
}
