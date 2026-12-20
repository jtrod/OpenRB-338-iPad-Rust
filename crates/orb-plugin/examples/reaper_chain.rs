//! A ReBirth song as a REAPER project that rebuilds ReBirth's mixer and effects with the
//! instrument's per-device outputs and the effect plugins (task-351, `docs/plugin.md` section
//! 14; the project is `tests/reaper/chain.rs`'s). `tools/reaper_chain.py` runs it.
//!
//! ```text
//! cargo run --release -p orb-plugin --example reaper_chain -- SONG.rbs -o OUT.RPP [--stems]
//! ```
//!
//! `--stems` renders a stem of each device's track besides the master. The song is an RBS 4.x
//! song in song mode whose devices play one pattern each (the instrument plays it in Latch
//! Pattern Mode); its mixer and effect tracks become automation.

#[path = "../tests/reaper/chain.rs"]
mod chain;

fn main() {
    let mut song = None;
    let mut out = None;
    let mut stems = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = it.next(),
            "--stems" => stems = true,
            s if !s.starts_with('-') => song = Some(s.to_string()),
            s => {
                eprintln!("unknown option {s}");
                std::process::exit(2);
            }
        }
    }
    let (Some(song), Some(out)) = (song, out) else {
        eprintln!("usage: reaper_chain SONG.rbs -o OUT.RPP [--stems]");
        std::process::exit(2);
    };
    let bytes = std::fs::read(&song).unwrap_or_else(|e| {
        eprintln!("{song}: {e}");
        std::process::exit(1);
    });
    match chain::project(&bytes, stems) {
        Ok(p) => {
            std::fs::write(&out, p.rpp).unwrap_or_else(|e| {
                eprintln!("{out}: {e}");
                std::process::exit(1);
            });
            println!("{out}: {:.3} s at {} BPM", p.seconds, p.tempo);
        }
        Err(e) => {
            eprintln!("{song}: {e}");
            std::process::exit(1);
        }
    }
}
