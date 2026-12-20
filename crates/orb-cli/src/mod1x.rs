//! ReBirth 1.x mods from ReBirth 1.x executables (task-368, docs/rbm.md section 17):
//! `orb mod pack-1x` (a third-party 1.x mod, from its patched `.exe`) and `orb mod
//! pack-standard-1x` ("(1.x) Standard ReBirth", from ReBirth 1.5's own `ReBirth.exe`).
//!
//! A ReBirth 1.x mod was a whole ReBirth 1.x program with its resources replaced. ReBirth 1.x
//! keeps its panel as `RT_BITMAP` resources (type 2), 8-bit RLE8 device-independent bitmaps with
//! their own palettes, not as the JPEGs of 2.0, and its samples as `"AIFF"` resources. The mod
//! made of one holds:
//! - the 50 panel bitmaps a 1.x mod carries (2.0's 58 panel ids less the 909's, the compressor's
//!   and the shuffle button's, which 1.x has not; 1.5's 12553 is used by no code and is left out),
//!   as `<id>.jpg`, **at the exe's own sizes, unscaled**: ReBirth 1.x draws every bitmap 1:1
//!   (docs/ui_spec.md section 27.5), and orb's classic skin draws a `(1.x)` mod with 1.x's panel;
//! - `splash.jpg`: the about screen, resource 13000 (471 x 340, 4-bit RLE4), at 256 x 185 (the size
//!   of the earlier conversion's splashes);
//! - for `pack-1x`, the 808's 24 samples and the startup sound, the exe's AIFF resources
//!   1000..=1024 byte for byte (1024 is `Startup.aif`); `pack-standard-1x` has none, as ReBirth
//!   1.5's equal 2.01's (the built-in kit plays the same);
//! - for `pack-1x`, the INFO (name, description, version, URLs), the HEAD and every other file
//!   (`Demo.rbs`) of a mod given with `--like`: the earlier conversion's.
//!
//! The JPEGs are baseline, 4:4:4, IJG quality 92, as the earlier conversion's (docs/rbm.md
//! 17.2), from the `image` crate's encoder (pure Rust, deterministic), so a build is byte for
//! byte the same.

use image::imageops::FilterType;
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use orb_engine::samples::pe;
use rbm::Info;
use rbm::pack::{Entry, Manifest};

/// The standard mod's INFO name.
pub const NAME: &str = "(1.x) Standard ReBirth";

/// The panel bitmaps a 1.x mod carries: 2.0's 58 (docs/rbm.md 13.1) without 12564..=12571.
pub const IDS: [u16; 50] = [
    12015, 12016, 12017, 12019, 12020, 12030, 12031, 12032, 12040, 12041, 12057, 12058, 12060,
    12061, 12062, 12063, 12064, 12065, 12066, 12067, 12068, 12500, 12501, 12502, 12503, 12504,
    12505, 12506, 12507, 12509, 12510, 12520, 12521, 12522, 12523, 12524, 12525, 12550, 12551,
    12552, 12554, 12555, 12556, 12557, 12558, 12559, 12560, 12561, 12562, 12563,
];

/// The about screen made the splash, and the splash's size.
pub const SPLASH_ID: u16 = 13000;
pub const SPLASH_SIZE: [u32; 2] = [256, 185];

/// The JPEG quality of the earlier 1.x conversion (its quantization tables are IJG's at 92).
pub const QUALITY: u8 = 92;

const RT_BITMAP: u16 = 2;

const TEXT: &str = "ReBirth 1.5's own panel as a pre-2.0 (ReBirth 1.x) mod.\r\nMade by orb mod \
                    pack-standard-1x from ReBirth.exe 1.5.\r\nReBirth 1.5's drum samples equal \
                    2.01's, so the mod has none: the standard kit plays.";
const WEB: &str = "https://github.com/pingw33n/rb-mods";

/// A decoded bitmap: RGB, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

/// Decodes an `RT_BITMAP` resource: a BITMAPINFOHEADER (40 bytes), the palette and the bits,
/// with no file header. Takes 4- and 8-bit bitmaps, uncompressed (`BI_RGB`) or run-length
/// encoded (`BI_RLE8`, `BI_RLE4`), and uncompressed 24- and 32-bit ones (several 1.x mods
/// replaced bitmaps with 24-bit ones), bottom-up or top-down. Pixels an RLE skips (a delta or
/// an early end of line) take palette entry 0.
pub fn decode_dib(d: &[u8]) -> Result<Rgb, String> {
    let bad = |m: &str| format!("bad bitmap: {m}");
    let hsize = u32_at(d, 0).ok_or_else(|| bad("truncated"))? as usize;
    if hsize < 40 {
        return Err(bad("not a BITMAPINFOHEADER"));
    }
    let w = u32_at(d, 4).ok_or_else(|| bad("truncated"))? as i32;
    let h = u32_at(d, 8).ok_or_else(|| bad("truncated"))? as i32;
    let bits = u16_at(d, 14).ok_or_else(|| bad("truncated"))?;
    let comp = u32_at(d, 16).ok_or_else(|| bad("truncated"))?;
    let used = u32_at(d, 32).ok_or_else(|| bad("truncated"))? as usize;
    if !(1..=8192).contains(&w) || h == 0 || h.unsigned_abs() > 8192 {
        return Err(bad("size"));
    }
    let (w, top_down, h) = (w as usize, h < 0, h.unsigned_abs() as usize);
    if (bits == 24 || bits == 32) && comp == 0 {
        // direct color, BGR(X), rows padded to 4 bytes; a palette (biClrUsed) may precede it
        let data = d.get(hsize + 4 * used..).ok_or_else(|| bad("truncated"))?;
        let bpp = bits as usize / 8;
        let stride = (w * bpp).div_ceil(4) * 4;
        let mut pixels = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let src = if top_down { y } else { h - 1 - y };
            let row = data
                .get(src * stride..src * stride + w * bpp)
                .ok_or_else(|| bad("truncated bits"))?;
            for p in row.chunks_exact(bpp) {
                pixels.extend_from_slice(&[p[2], p[1], p[0]]);
            }
        }
        return Ok(Rgb {
            width: w as u32,
            height: h as u32,
            pixels,
        });
    }
    if bits != 4 && bits != 8 {
        return Err(bad(&format!("{bits} bits per pixel, compression {comp}")));
    }
    let colors = if used == 0 { 1usize << bits } else { used };
    let pal = d
        .get(hsize..hsize + 4 * colors)
        .ok_or_else(|| bad("truncated palette"))?;
    let data = &d[hsize + 4 * colors..];
    let mut idx = vec![0u8; w * h];
    match (comp, bits) {
        (0, _) => {
            let stride = (w * bits as usize).div_ceil(32) * 4;
            for y in 0..h {
                let row = data
                    .get(y * stride..(y + 1) * stride)
                    .ok_or_else(|| bad("truncated bits"))?;
                for x in 0..w {
                    idx[y * w + x] = if bits == 8 {
                        row[x]
                    } else {
                        (row[x / 2] >> (4 * (1 - x % 2))) & 0xF
                    };
                }
            }
        }
        (1, 8) | (2, 4) => rle(data, &mut idx, w, h, bits == 4).map_err(|m| bad(&m))?,
        _ => return Err(bad(&format!("compression {comp} with {bits} bits"))),
    }
    let mut pixels = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        // the rows are stored bottom-up unless the height is negative
        let src = if top_down { y } else { h - 1 - y };
        for x in 0..w {
            let i = idx[src * w + x] as usize;
            let c = pal
                .get(4 * i..4 * i + 3)
                .ok_or_else(|| bad("index past the palette"))?;
            pixels.extend_from_slice(&[c[2], c[1], c[0]]);
        }
    }
    Ok(Rgb {
        width: w as u32,
        height: h as u32,
        pixels,
    })
}

/// The RLE8 / RLE4 decoder into `idx` (rows in stored order, `w` x `h` indices).
fn rle(data: &[u8], idx: &mut [u8], w: usize, h: usize, four: bool) -> Result<(), String> {
    let (mut x, mut y, mut i) = (0usize, 0usize, 0usize);
    let byte = |i: usize| data.get(i).copied().ok_or("truncated RLE data".to_string());
    let mut put = |x: &mut usize, y: usize, v: u8| {
        if *x < w && y < h {
            idx[y * w + *x] = v;
        }
        *x += 1;
    };
    loop {
        let (n, v) = (byte(i)? as usize, byte(i + 1)?);
        i += 2;
        if n > 0 {
            for k in 0..n {
                let p = if four {
                    if k % 2 == 0 { v >> 4 } else { v & 0xF }
                } else {
                    v
                };
                put(&mut x, y, p);
            }
            continue;
        }
        match v {
            0 => {
                x = 0;
                y += 1;
            }
            1 => return Ok(()),
            2 => {
                x += byte(i)? as usize;
                y += byte(i + 1)? as usize;
                i += 2;
            }
            n => {
                let n = n as usize;
                let bytes = if four { n.div_ceil(2) } else { n };
                for k in 0..n {
                    let p = if four {
                        let b = byte(i + k / 2)?;
                        if k % 2 == 0 { b >> 4 } else { b & 0xF }
                    } else {
                        byte(i + k)?
                    };
                    put(&mut x, y, p);
                }
                // absolute runs are padded to a 16-bit boundary
                i += bytes + bytes % 2;
            }
        }
        if y >= h {
            return Ok(());
        }
    }
}

/// `img` resized to `size` with the Lanczos filter (the splash only).
fn resize(img: &Rgb, size: [u32; 2]) -> Rgb {
    if [img.width, img.height] == size {
        return img.clone();
    }
    let src = RgbImage::from_raw(img.width, img.height, img.pixels.clone()).expect("w * h * 3");
    let out = image::imageops::resize(&src, size[0], size[1], FilterType::Lanczos3);
    Rgb {
        width: size[0],
        height: size[1],
        pixels: out.into_raw(),
    }
}

/// A baseline JPEG of `img`, 4:4:4, at [`QUALITY`].
fn jpeg(img: &Rgb) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode(
            &img.pixels,
            img.width,
            img.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// What went into a mod.
#[derive(Debug, Clone)]
pub struct Built {
    /// The mod file, recrypted.
    pub bytes: Vec<u8>,
    /// The JPEGs embedded, `splash.jpg` included.
    pub jpegs: usize,
    /// The samples embedded.
    pub samples: usize,
    /// The panel bitmaps the exe has at another size than ReBirth 1.5's own: id and size.
    pub sizes: Vec<(u16, [u32; 2])>,
}

/// The size of each panel bitmap in ReBirth 1.5's own exe (docs/rbm.md 17.1).
pub fn standard_size(id: u16) -> Option<[u32; 2]> {
    const W: [(u16, [u32; 2]); 8] = [
        (12061, [82, 83]),
        (12062, [16, 395]),
        (12064, [82, 104]),
        (12559, [67, 25]),
        (12560, [67, 25]),
        (12561, [67, 25]),
        (12562, [67, 25]),
        (12563, [67, 25]),
    ];
    W.iter().find(|(i, _)| *i == id).map(|(_, s)| *s)
}

/// A panel JPEG: its file name, its bytes and its size.
type PanelFile = (String, Vec<u8>, [u32; 2]);

/// The panel JPEGs and the splash of a ReBirth 1.x exe, in the mod's order.
fn panel(exe: &[u8]) -> Result<Vec<PanelFile>, String> {
    let res = pe::id_type_resources(exe, RT_BITMAP).map_err(|e| format!("the exe: {e}"))?;
    let get = |id: u16| -> Result<Rgb, String> {
        let r = res.iter().find(|r| r.id == id).ok_or_else(|| {
            format!("the exe has no bitmap resource {id} (not a ReBirth 1.x exe?)")
        })?;
        decode_dib(r.data).map_err(|e| format!("the exe's bitmap {id}: {e}"))
    };
    let mut out = Vec::new();
    for id in IDS {
        let img = get(id)?;
        out.push((format!("{id}.jpg"), jpeg(&img)?, [img.width, img.height]));
    }
    let splash = resize(&get(SPLASH_ID)?, SPLASH_SIZE);
    out.push(("splash.jpg".into(), jpeg(&splash)?, SPLASH_SIZE));
    Ok(out)
}

fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        path: name.into(),
    }
}

/// Builds "(1.x) Standard ReBirth" from the bytes of ReBirth 1.5's `ReBirth.exe`.
pub fn build_standard(exe: &[u8]) -> Result<Built, String> {
    let panel = panel(exe).map_err(|e| format!("ReBirth.exe: {e}"))?;
    let manifest = Manifest {
        info: Info {
            text: TEXT.into(),
            ftp: String::new(),
            web: WEB.into(),
            name: NAME.into(),
            version: Some((1, 0, 0)),
        },
        info_raw: None,
        head: None,
        files: panel.iter().map(|(n, _, _)| entry(n)).collect(),
    };
    let files: Vec<Vec<u8>> = panel.into_iter().map(|(_, d, _)| d).collect();
    let jpegs = files.len();
    let bytes = rbm::pack::pack(&manifest, &files).map_err(|e| e.to_string())?;
    Ok(Built {
        bytes,
        jpegs,
        samples: 0,
        sizes: Vec::new(),
    })
}

/// Builds a 1.x mod from the bytes of its ReBirth 1.x exe, with the INFO, HEAD and other files
/// of `like` (the unpacked earlier conversion of the same mod): its panel bitmaps and splash
/// as [`build_standard`]'s, its samples the exe's AIFF resources 1000..=1024 that it has.
pub fn build(exe: &[u8], like: &rbm::pack::Unpacked) -> Result<Built, String> {
    let aiff = pe::named_type_resources(exe, "AIFF").map_err(|e| format!("the exe: {e}"))?;
    let panel = panel(exe)?;
    let mut sizes = Vec::new();
    for (name, _, size) in &panel {
        let id = name.trim_end_matches(".jpg").parse::<u16>().unwrap_or(0);
        let want = standard_size(id).or_else(|| rbm_standard_size(id));
        if want.is_some_and(|w| w != *size) {
            sizes.push((id, *size));
        }
    }
    let mut m = like.manifest.clone();
    m.files.clear();
    let mut files = Vec::new();
    let jpegs = panel.len();
    for (name, data, _) in panel {
        m.files.push(entry(&name));
        files.push(data);
    }
    let mut samples = 0;
    for id in 1000..=1024u16 {
        let Some(r) = aiff.iter().find(|r| r.id == id) else {
            continue;
        };
        orb_engine::samples::Sample::from_aiff(r.data)
            .map_err(|e| format!("the exe's AIFF {id}: {e}"))?;
        m.files.push(entry(rbm::slot_name(id).expect("a slot id")));
        files.push(r.data.to_vec());
        samples += 1;
    }
    // the other files of the earlier conversion (Demo.rbs), in its order
    for (e, data) in like.manifest.files.iter().zip(&like.files) {
        let n = e.name.to_ascii_lowercase();
        if !(n.ends_with(".jpg") || n.ends_with(".aif")) {
            m.files.push(e.clone());
            files.push(data.clone());
        }
    }
    let bytes = rbm::pack::pack(&m, &files).map_err(|e| e.to_string())?;
    Ok(Built {
        bytes,
        jpegs,
        samples,
        sizes,
    })
}

/// The size of a panel bitmap that ReBirth 1.5 shares with 2.01 (the embedded standard mod's).
fn rbm_standard_size(id: u16) -> Option<[u32; 2]> {
    let jpg = rbm::standard::builtin_file(&format!("{id}.jpg"))?;
    let img = image::load_from_memory_with_format(&jpg, image::ImageFormat::Jpeg).ok()?;
    Some([img.width(), img.height()])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A BITMAPINFOHEADER with `colors` palette entries (entry k is (k, 2k, 3k) as RGB).
    fn dib(w: i32, h: i32, bits: u16, comp: u32, colors: u32, data: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        for v in [40u32, w as u32, h as u32] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&bits.to_le_bytes());
        for v in [comp, data.len() as u32, 2835, 2835, colors, 0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        for k in 0..colors {
            let k = k as u8;
            d.extend_from_slice(&[k.wrapping_mul(3), k.wrapping_mul(2), k, 0]);
        }
        d.extend_from_slice(data);
        d
    }

    fn rgb(k: u8) -> [u8; 3] {
        [k, k.wrapping_mul(2), k.wrapping_mul(3)]
    }

    fn row(img: &Rgb, y: usize) -> Vec<u8> {
        let w = img.width as usize * 3;
        img.pixels[y * w..(y + 1) * w].to_vec()
    }

    #[test]
    fn rle8_runs_absolute_runs_deltas_and_bottom_up_rows() {
        // stored row 0 (the bottom): 3 x 5, then an absolute run 7 8 9 (padded); end of line;
        // row 1 (the top): a delta of 2 right, 1 x 4, end of bitmap
        let data = [3, 5, 0, 3, 7, 8, 9, 0, 0, 0, 0, 2, 2, 0, 1, 4, 0, 1];
        let img = decode_dib(&dib(6, 2, 8, 1, 16, &data)).unwrap();
        assert_eq!((img.width, img.height), (6, 2));
        let top: Vec<u8> = [0, 0, 4, 0, 0, 0].iter().flat_map(|&k| rgb(k)).collect();
        let bottom: Vec<u8> = [5, 5, 5, 7, 8, 9].iter().flat_map(|&k| rgb(k)).collect();
        assert_eq!(row(&img, 0), top);
        assert_eq!(row(&img, 1), bottom);
    }

    #[test]
    fn rle4_and_uncompressed_bitmaps() {
        // 4-bit RLE: 5 pixels alternating 1 and 2, an absolute run 3 4 5 (2 bytes, padded)
        let data = [5, 0x12, 0, 3, 0x34, 0x50, 0, 1];
        let img = decode_dib(&dib(8, 1, 4, 2, 16, &data)).unwrap();
        let want: Vec<u8> = [1, 2, 1, 2, 1, 3, 4, 5]
            .iter()
            .flat_map(|&k| rgb(k))
            .collect();
        assert_eq!(img.pixels, want);
        // 8-bit, top-down (negative height), rows padded to 4 bytes
        let data = [1, 2, 3, 0, 4, 5, 6, 0];
        let img = decode_dib(&dib(3, -2, 8, 0, 8, &data)).unwrap();
        let want: Vec<u8> = [1, 2, 3, 4, 5, 6].iter().flat_map(|&k| rgb(k)).collect();
        assert_eq!(img.pixels, want);
    }

    #[test]
    fn bad_bitmaps_are_errors() {
        assert!(decode_dib(b"short").is_err());
        assert!(decode_dib(&dib(2, 2, 16, 0, 0, &[0; 16])).is_err());
        // 24-bit, bottom-up, BGR, rows padded to 4 bytes
        let img = decode_dib(&dib(1, 2, 24, 0, 0, &[1, 2, 3, 0, 4, 5, 6, 0])).unwrap();
        assert_eq!(img.pixels, [6, 5, 4, 3, 2, 1]);
        // a run past the data's end
        assert!(decode_dib(&dib(4, 1, 8, 1, 4, &[0, 3, 1])).is_err());
    }

    #[test]
    fn the_jpegs_have_the_1x_mods_form() {
        let img = Rgb {
            width: 16,
            height: 8,
            pixels: (0..16 * 8 * 3).map(|i| (i * 7 % 256) as u8).collect(),
        };
        let j = jpeg(&img).unwrap();
        assert_eq!(j, jpeg(&img).unwrap());
        // the luminance table at IJG quality 92 starts 3 2 2 2 (zigzag 16 11 12 14 x 0.16)
        let dqt = j.windows(2).position(|w| w == [0xFF, 0xDB]).unwrap();
        assert_eq!(&j[dqt + 5..dqt + 9], &[3, 2, 2, 2]);
        // 4:4:4: every component samples 1 x 1
        let sof = j.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        assert_eq!([j[sof + 11], j[sof + 14], j[sof + 17]], [0x11; 3]);
        let s = resize(&img, [20, 10]);
        assert_eq!((s.width, s.height, s.pixels.len()), (20, 10, 600));
    }

    #[test]
    fn not_a_pe_is_an_error() {
        assert!(build_standard(b"nope").unwrap_err().contains("ReBirth.exe"));
    }
}
