//! task-335: a 303 step whose tone, with Up and the Tune knob, indexes past the 6144-entry pitch
//! table plays as the original reads it (FILT after the table, zeros past FILT;
//! `Tables::tb303_inc`, `docs/original_bugs.md` OB-28) instead of panicking. The values read are
//! checked by the unit test `tb303::tests::pitch_past_the_table`.

mod common;

use std::sync::Arc;

use orb_engine::frame::export;
use orb_engine::frame::{Devices, Engine};
use orb_engine::tables::Tables;

/// A song whose first 303 plays tone `note` with Up on every step at Tune `tune`, through
/// channel 0, the drums silent; its export's samples.
fn render(tables: &Arc<Tables>, note: u8, tune: u8, vintage: bool) -> Vec<i16> {
    let mut f = rbs::Song::empty();
    f.glob.vintage = vintage as u8;
    f.mixer.master = 100;
    f.mixer.channels[0].level = 100;
    let t = &mut f.tb303[0];
    t.params = [1, 0, tune, 64, 64, 64, 64, 64, 0];
    for (i, s) in t.patterns[0].steps.iter_mut().enumerate() {
        s.note = note;
        s.up = 1;
        s.rest = 0;
        s.accent = (i % 2) as u8;
        s.slide = (i % 3 == 0) as u8;
    }
    let s = orb_engine::load::convert(&f).unwrap();
    let mut eng = Engine::new(
        tables.clone(),
        Devices::implemented(Some(common::samples())),
    );
    export::export_song(&mut eng, &s, 0).unwrap()
}

#[test]
fn a_tone_past_the_pitch_table_plays() {
    let tables = Arc::new(Tables::new());
    for vintage in [false, true] {
        // tone 12 with Up at Tune +12 is the table's top octave: the reference point
        let normal = render(&tables, 12, 127, vintage);
        assert!(normal.iter().any(|&x| x != 0), "vintage {vintage}: silent");
        // tone 200 with Up: index (200 + 12 + tune)*64 + 3072, 15872..17408, in FILT
        for tune in [0, 64, 127] {
            let out = render(&tables, 200, tune, vintage);
            assert_eq!(out.len(), normal.len());
            assert!(
                out.iter().any(|&x| x != 0),
                "vintage {vintage}, tune {tune}: silent"
            );
            assert_ne!(out, normal, "vintage {vintage}, tune {tune}");
        }
        // Tune 128..255 reads past the tune table (the 303's vtable): past FILT, increment 0
        for tune in [128, 255] {
            let out = render(&tables, 200, tune, vintage);
            assert_eq!(out.len(), normal.len());
        }
    }
}
