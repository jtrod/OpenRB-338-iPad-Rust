//! The template of a new song (task-288): four sample patterns in A1, the lead in the first
//! 303, the bass in the second, and one each in the 808 and the 909. Every other pattern stays
//! empty, and knobs and settings stay as a new song has them.
//!
//! The patterns are `assets/patterns/*.json` in the Edit > Copy Pattern format (task-319's
//! clipboard document)
//! ([`crate::pattern_json`]), embedded and parsed when a new song is made. This is a UI
//! template over the engine's empty song (`rbs::Song::empty`, the CLI and the corpus are not
//! changed); a song opened from a file does not get it.

use orb_engine::frame::Engine;
use orb_engine::song::Device;

use crate::pattern_json;

/// The four files, by row: the first 303, the second 303, the 808, the 909.
pub const FILES: [&str; 4] = [
    include_str!("../../../assets/patterns/303-lead.json"),
    include_str!("../../../assets/patterns/303-bass.json"),
    include_str!("../../../assets/patterns/808.json"),
    include_str!("../../../assets/patterns/909.json"),
];

/// The devices of the four rows.
const ROWS: [Device; 4] = [
    Device::Tb303_1,
    Device::Tb303_2,
    Device::Tr808,
    Device::Tr909,
];

/// The bytes of A1 of each row, as the engine holds a pattern (98 for a 303, 194 for a drum
/// machine).
pub fn a1() -> [Vec<u8>; 4] {
    std::array::from_fn(|r| {
        let p = pattern_json::parse(FILES[r]).expect("the template's patterns parse");
        assert_eq!(
            p.device,
            pattern_json::device_of_row(r),
            "the template's row {r}"
        );
        p.bytes
    })
}

/// Puts the template into A1 of each row of `e`, an engine of a new empty song.
pub fn apply(e: &mut Engine) {
    for (d, bytes) in ROWS.into_iter().zip(a1()) {
        e.pattern(d, 0, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patterns are the ones task-288 gave (the bytes pinned by SHA-256, unchanged since the
    /// files were rewritten in the clipboard format of task-319), and each file is exactly the
    /// text Edit > Copy Pattern writes of its pattern.
    #[test]
    fn files_are_the_copies_of_the_given_patterns() {
        use sha2::{Digest, Sha256};
        let want = [
            "78c37697710ef78f6e8da93350304d47979ee7fa795b181ee7e01396a6296aa2",
            "f3a44cdc291f53395a7682da73f47ba4971529bd5bfd7fbcaa87df652687eb79",
            "2e01f756a8a72c723431e62165921f53a00003459defdbc6ad1ade4adb719adc",
            "cc74796ac3a6eca603421a3f2120d0b260c66a37be74001f00f9e87b6f0302cb",
        ];
        for (r, (bytes, w)) in a1().iter().zip(want).enumerate() {
            let h: String = Sha256::digest(bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(h, w, "row {r}");
            assert_eq!(
                pattern_json::to_json(r, bytes).unwrap(),
                FILES[r],
                "row {r}"
            );
        }
    }

    #[test]
    fn each_file_parses_for_its_row() {
        let a = a1();
        for (r, bytes) in a.iter().enumerate() {
            let n = if r < 2 { 98 } else { 194 };
            assert_eq!(bytes.len(), n, "row {r}");
            assert_eq!(bytes[0], 0, "shuffle off");
            assert_eq!(bytes[1], 16, "length 16");
        }
    }
}
