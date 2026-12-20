//! The MIDI Input choice in the settings file (task-373): the keys `midi_*`, the default, the
//! values skipped when wrong, and another instance's choice surviving a save.

use std::fs;

use orb_player::midi_in::Device;
use orb_ui::settings::{MidiChoice, Settings};

#[test]
fn the_midi_choice_round_trips_through_toml() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("ui.toml");
    let mut s = Settings::load_from(&file);
    assert_eq!(
        s.midi,
        MidiChoice {
            device: Device::Any,
            channel: 1
        }
    );
    s.save().unwrap();
    let t: toml::Table = fs::read_to_string(&file).unwrap().parse().unwrap();
    assert_eq!(t["midi_input"].as_str(), Some("any"));
    assert_eq!(t["midi_channel"].as_integer(), Some(1));
    assert!(!t.contains_key("midi_input_device"));
    for chosen in [
        MidiChoice {
            device: Device::Named("IAC Driver \"Bus 1\"".into()),
            channel: 16,
        },
        MidiChoice {
            device: Device::Off,
            channel: 5,
        },
    ] {
        s.set_midi(chosen.clone());
        s.save().unwrap();
        assert_eq!(Settings::load_from(&file).midi, chosen);
    }
    // another instance's save of an unrelated key keeps the choice
    let mut other = Settings::load_from(&file);
    other.set_startup_sound(false);
    other.save().unwrap();
    assert_eq!(Settings::load_from(&file).midi.device, Device::Off);
    let t: toml::Table = fs::read_to_string(&file).unwrap().parse().unwrap();
    assert_eq!(t["midi_input"].as_str(), Some("none"));
}

#[test]
fn a_bad_midi_value_is_skipped() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("ui.toml");
    for (text, want) in [
        (
            "midi_input = \"device\"\nmidi_channel = 17\n",
            MidiChoice::default(),
        ),
        ("midi_input = 3\nmidi_channel = 0\n", MidiChoice::default()),
        (
            "midi_input = \"device\"\nmidi_input_device = \"Keys\"\nmidi_channel = 10\n",
            MidiChoice {
                device: Device::Named("Keys".into()),
                channel: 10,
            },
        ),
        (
            "midi_input = \"what\"\nmidi_input_device = \"Keys\"\n",
            MidiChoice::default(),
        ),
    ] {
        fs::write(&file, text).unwrap();
        assert_eq!(Settings::load_from(&file).midi, want, "{text}");
    }
}
