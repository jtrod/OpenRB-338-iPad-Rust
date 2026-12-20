//! The `orb` command line tool: renders an `.rbs` song to audio (`orb render`), compares renders
//! with their references (`orb compare`), plays a song through the audio output with the
//! real-time player (`orb play`, which runs `orb-play` from its own folder), prints a song's
//! metadata (`orb info`), rewrites a mod to need no RB20FUL.DAT (`orb mod recrypt`), and builds the
//! standard mod, the built-in kit and panel as a mod (`orb mod pack-standard`). orb embeds that mod
//! (`assets/Standard.rbm`) and takes the built-in drum samples from it. `orb mod unpack` and `orb
//! mod pack` turn a recrypted mod into a folder of its files with a mod.toml and back.
//!
//! Exit codes: 0 success, 1 the song or the output failed (unreadable, invalid, not writable)
//! or, for `compare`, a song differs from its reference, 2 a usage error (bad arguments,
//! unknown output extension), 3 `orb play` found no `orb-play` next to `orb`. `orb play` returns
//! orb-play's own exit code otherwise (1 or 2 as above; 130 after a second Ctrl+C).

mod compare;
mod levels;
mod modcmd;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand};
use orb_cli::encode::Format;
use orb_cli::mods::ModOpts;
use orb_cli::render::{Renderer, load_song, warn_unsupported};
use orb_cli::{Fail, fail};
use orb_engine::song::{MAX_TICK, TICKS_PER_BAR};

#[derive(Parser)]
#[command(
    name = "orb",
    // Without it clap takes the usage name from argv[0], so Windows says "orb.exe".
    bin_name = "orb",
    about = "ReBirth RB-338 engine reimplementation",
    after_help = concat!(
        "The guides:\n",
        "  orb help song-json   The JSON format of songs (orb to-json, orb from-json)\n",
        "  orb help composing   How to write a song that sounds good, and check it",
    ),
    // `orb help` is ours: it also prints the guides (`orb help song-json`, `orb help composing`)
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Render a song's loop as the original's "Export Loop as Audio File" does (44.1 kHz, 16-bit
    /// stereo), encoded by the output extension: .wav, .flac (lossless) or .ogg (Vorbis).
    Render {
        /// The song, an .rbs file.
        input: PathBuf,
        /// The output file: .wav, .flac or .ogg.
        #[arg(short, long)]
        output: PathBuf,
        /// Ogg Vorbis quality, -0.2 (smallest) to 1.0 (best). Ignored for other formats.
        #[arg(long, default_value_t = 0.5, allow_hyphen_values = true)]
        quality: f32,
        /// Render the bars START:END instead of the song's loop. Bars are the original's song
        /// positions, counted from 0 as in the file (tick = bar * 768, four beats of 192
        /// ticks); END is exclusive, so 0:2 is the first two bars.
        #[arg(long, value_name = "START:END")]
        range: Option<String>,
        /// The initial-state preset: the number of idle 64-frame blocks the engine runs before
        /// the export starts. The default, 9088, is the reference corpus' capture protocol; the
        /// original's own export starts from whatever the running app was doing.
        #[arg(long, default_value_t = 9088, value_name = "N")]
        idle_blocks: u32,
        /// The song's mod is looked up in this folder of .rbm files, by the name in the song
        /// (the mod's INFO name, as the original's Mods menu, ignoring ASCII case).
        /// Default: the ORB_MOD_DIR environment variable, then a Mods folder next to the orb
        /// binary, then the usual install locations on Windows. "Standard ReBirth", the
        /// built-in kit, needs none: orb embeds it. A mod's missing samples come from it.
        /// Only recrypted mods (orb mod recrypt) load; a mod that is not is still found by name
        /// and fails with an error that says to run orb mod recrypt on it.
        #[arg(long, value_name = "DIR")]
        mod_dir: Option<PathBuf>,
        /// Use this .rbm mod whatever mod the song names.
        #[arg(long = "mod", value_name = "FILE")]
        mod_file: Option<PathBuf>,
        /// When the song's mod is not found, render with the built-in kit (with a warning)
        /// instead of failing; the original offers the same as "Standard".
        #[arg(long)]
        standard_kit: bool,
    },
    /// Play a song in the real-time player, for listening (no UI): runs the `orb-play` program
    /// from the folder of this `orb`, with every argument after `play` passed on unchanged,
    /// and exits with its exit code. Without it there, exit code 3. `orb-play --help` lists the
    /// options: the song, --bar, --seconds, --mod-dir, --mod, --standard-kit.
    #[command(
        trailing_var_arg = true,
        allow_hyphen_values = true,
        override_usage = "orb play ARGS..."
    )]
    Play {
        /// The arguments of orb-play (the song first).
        #[arg(num_args = 0.., allow_hyphen_values = true, value_name = "ARGS")]
        args: Vec<std::ffi::OsString>,
    },
    /// Print a song's metadata, as File > Info of the UI shows it: the format and version, the
    /// window title, the more text, the web page, the copyright, the mod and where it resolves
    /// (the built-in kit, a file of the mod folder, missing, or not checked), the tempo, the
    /// shuffle, the mode (song or pattern), the loop (from and to, as song positions, and its
    /// length in bars) and the synth sound. Reads RBS 4.x files and ReBirth 1.x MIDI-file songs.
    /// One `Label: value` per line; a text of several lines is indented below its label.
    ///
    /// `--json` prints one object with stable keys: file, format ("rbs" or "rb1x"), version,
    /// title, text, web_page, copyright, mod_name, mod_resolution ("builtin", "file", "missing"
    /// or "not_checked"), mod_file (path or null), mod_web, mod_ftp, tempo_bpm, shuffle, mode
    /// ("song" or "pattern"), loop_on, loop_start and loop_end (the loop as song positions,
    /// "bar.step" counted from 1 as in the song JSON, "1.1" and "89.1"; the end is exclusive),
    /// loop_bars (its length in bars), synth_sound ("vintage" or "rebirth2"), last_event (the
    /// position of the latest track event, "87.4", null when there are none) and
    /// last_event_tick (its tick, 768 a bar).
    ///
    /// An .rbs song has no length field: the original plays to the end of bar 999 (tick
    /// 767231, 0x1001F484) unless the loop is on, so "Last event" is the nearest thing to the
    /// song's length. "none" means a song with no track events. A 1.x song has no copyright
    /// or mod addresses (empty). Exit codes as render's: 1 for an unreadable or invalid song.
    Info {
        /// The song, an .rbs file.
        input: PathBuf,
        /// Look the song's mod up in this folder of .rbm files, as in render (default: the
        /// ORB_MOD_DIR environment variable). With neither, the mod is "not checked".
        #[arg(long, value_name = "DIR")]
        mod_dir: Option<PathBuf>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Measure a song or a render per bar, for checking a mix without listening. A song (.rbs) is
    /// rendered first, as orb render does (the same options for mods); a render (.wav or .flac,
    /// 16-bit stereo, 44.1 kHz only) is read, and needs --tempo.
    ///
    /// Per bar, one line: the peak and the RMS in dBFS (0 is full scale), the brightness ("bright",
    /// the frequency of a sine wave as steep as the bar's sound: a closed filter brings it down,
    /// an open one up; read it on a --solo render), and a mark: "silent" when the peak stays below
    /// -60 dBFS, "CLIPS" when it reaches full scale. Each bar is measured from 64 frames before
    /// its start, because hits start up to 63 frames before their time; the bar before an entry
    /// still reads "silent". The RMS and the peak are over both channels, the brightness is of the
    /// left one.
    ///
    /// Bars are song positions counted from 1, as in the song JSON and orb info: a song's first
    /// bar is its loop's start (with --range 8:12, which renders as orb render does, from a fresh
    /// engine, the lines are the bars 9 to 12); the first bar of a WAV or FLAC is 1.
    ///
    /// --steps adds the RMS in dBFS of each 16th of the bar: the rhythm of a filter, an echo
    /// between the notes. --solo CHANNEL renders with the other three channels off (the same as
    /// their switches off in "mixer"): 303-1, 303-2, 808 or 909. --sections 1:8,9:24 prints one
    /// line per range of bars (both ends included, as printed) in place of the bars: the peak,
    /// RMS and brightness over the whole range (not with --steps).
    ///
    /// --json prints one object: input, tempo_bpm and "bars" (or "sections") whose entries have
    /// bar (or first and last), peak_db, rms_db (null for digital silence), bright_hz, mark
    /// (null, "silent" or "CLIPS") and, with --steps, steps_db (16 values).
    Levels {
        /// The song (.rbs) or the render (.wav or .flac).
        input: PathBuf,
        /// Render the bars START:END of the song, as in render: counted from 0, END exclusive,
        /// so 8:12 measures the bars 9 to 12. Songs only.
        #[arg(long, value_name = "START:END")]
        range: Option<String>,
        /// Add the RMS of each 16th of the bar.
        #[arg(long)]
        steps: bool,
        /// Render one machine alone: 303-1, 303-2, 808 or 909. Songs only.
        #[arg(long, value_name = "CHANNEL")]
        solo: Option<String>,
        /// One summary line per range of bars, FIRST:LAST (both included, counted from 1),
        /// separated by commas: 1:8,9:24.
        #[arg(long, value_name = "A:B,...")]
        sections: Option<String>,
        /// The tempo in BPM, 1 to 1000, which a WAV or a FLAC needs; a song has its own and
        /// refuses it.
        #[arg(long, value_name = "BPM")]
        tempo: Option<f64>,
        /// The initial-state preset, as in render.
        #[arg(long, default_value_t = 9088, value_name = "N")]
        idle_blocks: u32,
        /// As in render: the folder of .rbm mods the song's mod is looked up in.
        #[arg(long, value_name = "DIR")]
        mod_dir: Option<PathBuf>,
        /// As in render: use this .rbm mod whatever mod the song names.
        #[arg(long = "mod", value_name = "FILE")]
        mod_file: Option<PathBuf>,
        /// As in render: render with the built-in kit when the song's mod is not found.
        #[arg(long)]
        standard_kit: bool,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Write a song as readable JSON: what it sounds like and what orb info shows, for reading
    /// and editing by hand or by an agent. RBS 4.x and ReBirth 1.x songs.
    #[command(after_help = "The format: orb help song-json")]
    ToJson {
        /// The song, an .rbs file.
        input: PathBuf,
        /// The JSON file to write (default: standard output).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Write the RBS 4.2 song of a JSON document (orb to-json's format). A value the document
    /// omits takes the default of a new song, or with --merge-onto the base song's.
    #[command(after_help = "The format: orb help song-json")]
    FromJson {
        /// The JSON document.
        input: PathBuf,
        /// The .rbs file to write.
        #[arg(short, long, required_unless_present = "check")]
        output: Option<PathBuf>,
        /// Take every value the document omits from this song (.rbs, 4.x or 1.x).
        #[arg(long, value_name = "SONG")]
        merge_onto: Option<PathBuf>,
        /// Only check the document (and the merge); write nothing.
        #[arg(long, conflicts_with = "output")]
        check: bool,
    },
    /// Render songs and compare each with its reference, byte for byte as a WAV: prints EQUAL
    /// or the first difference (frame, time, bar, channel, both values) per song, and exits 1
    /// when any song differs. Either `SONG --reference REF` or `--manifest PATH [NAME...]`.
    // a developer tool (task-137): not in `orb --help`, still works
    #[command(hide = true)]
    Compare {
        /// With --reference: the song, an .rbs file. With --manifest: the entries to compare,
        /// as NAME or SET/NAME (all of the sets' entries when none is given).
        names: Vec<String>,
        /// The reference of the one song: a .flac or a .wav (16-bit stereo 44100 Hz).
        #[arg(long, value_name = "PATH")]
        reference: Option<PathBuf>,
        /// A corpus manifest, e.g. tests/refs/manifest.json.
        #[arg(long, value_name = "PATH")]
        manifest: Option<PathBuf>,
        /// With --manifest: the sets to compare, comma-separated (default diag,app,shipped,
        /// plus mod,modapp when a mod folder is given with --mod-dir or ORB_MOD_DIR).
        #[arg(long = "set", value_name = "SET", value_delimiter = ',')]
        sets: Vec<String>,
        /// The idle 64-frame blocks before the export, as in render. Default: each manifest
        /// entry's own idle_blocks, or 9088 for a single song.
        #[arg(long, value_name = "N")]
        idle_blocks: Option<u32>,
        /// As in render: the song's mod is looked up in this folder of .rbm files, by the name
        /// in the song (the mod's INFO name, as the original's Mods menu, ignoring ASCII
        /// case). Default: the ORB_MOD_DIR environment variable, then a Mods folder next to
        /// the orb binary, then the usual install locations on Windows. "Standard ReBirth", the
        /// built-in kit, needs none: orb embeds it.
        /// Only recrypted mods (orb mod recrypt) load; a mod that is not is still found by name
        /// and fails with an error that says to run orb mod recrypt on it.
        #[arg(long, value_name = "DIR")]
        mod_dir: Option<PathBuf>,
        /// Use this .rbm mod whatever mod the song names.
        #[arg(long = "mod", value_name = "FILE")]
        mod_file: Option<PathBuf>,
        /// When the song's mod is not found, render with the built-in kit (with a warning)
        /// instead of failing; the original offers the same as "Standard".
        #[arg(long)]
        standard_kit: bool,
    },
    /// Write the index of the rb-songs and rb-mods collections that the web version fetches
    /// instead of listing the repositories: per song its folder, file name, size, SHA-256, a
    /// few facts of `orb info --json` and the mods its mod name matches; per mod its file name,
    /// size, SHA-256, INFO name and whether it is recrypted. Compact JSON, sorted, no
    /// timestamps: the same files and commits give the same bytes. Paths are relative to each
    /// repository's root (they start with the folder's own name, `songs/` or `mods/`), so
    /// `raw_base` + path is the URL.
    ///
    /// Top-level keys: format ("orb-web-index"), version (2), songs_repo and mods_repo
    /// (name, commit, raw_base; null without --songs-commit / --mods-commit), mods_dir,
    /// song_dirs, song_columns, songs, mod_columns, mods. A table's rows are arrays in the order
    /// of its columns: songs dir (index in song_dirs), file, size, sha256 (base64url), error
    /// (null, or why orb cannot read the song, and then the rest is null), format, version,
    /// title, mod_name, tempo_bpm, mode, loop_on, loop_bars and mod_variants (indexes in mods of
    /// every mod whose INFO name matches, ignoring ASCII case, in orb's order: the bytes of the
    /// file name); mods file, size, sha256, name (INFO name, null when it has none or is no
    /// mod), recrypted (0 or 1) and error. Mods are read in the top level of the folder only,
    /// as orb does; songs in all folders below. docs/web.md section 8.
    // a developer tool (task-137): not in `orb --help`, still works
    #[command(hide = true)]
    WebIndex {
        /// The folder of the songs (the `songs` folder of rb-songs), searched for .rbs files.
        #[arg(
            long,
            value_name = "DIR",
            required_unless_present_any = ["songs_part", "write_mods_part"]
        )]
        songs: Option<PathBuf>,
        /// The folder of the recrypted mods (the `mods` folder of rb-mods), searched for .rbm
        /// files.
        #[arg(
            long,
            value_name = "DIR",
            required_unless_present_any = ["mods_part", "write_songs_part"]
        )]
        mods: Option<PathBuf>,
        /// The commit of rb-songs the files are at (pins raw_base).
        #[arg(long, value_name = "SHA")]
        songs_commit: Option<String>,
        /// The commit of rb-mods the files are at (pins raw_base).
        #[arg(long, value_name = "SHA")]
        mods_commit: Option<String>,
        /// Take the songs from this part (made by --write-songs-part) instead of --songs.
        #[arg(long, value_name = "FILE", conflicts_with = "songs")]
        songs_part: Option<PathBuf>,
        /// Take the mods from this part (made by --write-mods-part) instead of --mods.
        #[arg(long, value_name = "FILE", conflicts_with = "mods")]
        mods_part: Option<PathBuf>,
        /// Write what --songs alone gives (the rows without mod_variants) to FILE and stop: the
        /// CI caches it per rb-songs commit. --mods is not needed then.
        #[arg(long, value_name = "FILE", requires = "songs")]
        write_songs_part: Option<PathBuf>,
        /// Write what --mods alone gives to FILE and stop.
        #[arg(long, value_name = "FILE", requires = "mods")]
        write_mods_part: Option<PathBuf>,
        /// The index to write (not with --write-songs-part / --write-mods-part).
        #[arg(
            short,
            long,
            value_name = "FILE",
            required_unless_present_any = ["write_songs_part", "write_mods_part"]
        )]
        output: Option<PathBuf>,
        /// Also write the index in format 1 (the layout of before task-338: version 1, no mode,
        /// loop_on, loop_start_bar and loop_bars columns) to FILE, for the web apps deployed
        /// earlier (task-346).
        #[arg(
            long,
            value_name = "FILE",
            conflicts_with_all = ["write_songs_part", "write_mods_part"]
        )]
        output_v1: Option<PathBuf>,
    },
    /// Work with .rbm mods: recrypt, unpack, pack, pack-standard, pack-standard-1x and pack-1x.
    #[command(name = "mod", subcommand)]
    Mod(ModCmd),
    /// Print this message or the help of the given subcommand(s)
    Help {
        /// A command (`orb help render`, `orb help mod pack`) or a guide: song-json, the JSON
        /// format of `orb to-json` and `orb from-json`; composing, how to write a song that
        /// sounds good and check it.
        #[arg(value_name = "COMMAND")]
        topic: Vec<String>,
    },
}

/// The guides `orb help GUIDE` prints.
const GUIDES: [(&str, &str); 2] = [
    ("song-json", include_str!("../../../docs/song_json.md")),
    ("composing", include_str!("../../../docs/composing.md")),
];

/// `orb help [TOPIC]`: a guide, or what `orb [COMMAND...] --help` prints.
fn help(topic: &[String]) -> Result<(), Fail> {
    if let [t] = topic
        && let Some((_, text)) = GUIDES.iter().find(|g| g.0 == t)
    {
        print!("{text}");
        return Ok(());
    }
    if let Some(t) = topic.first()
        && Cli::command().find_subcommand(t).is_none()
    {
        let guides: Vec<&str> = GUIDES.iter().map(|g| g.0).collect();
        return Err(fail(
            2,
            format!(
                "no command or guide '{t}'. The guides: {}. The commands: orb --help",
                guides.join(", ")
            ),
        ));
    }
    let mut args = vec!["orb".to_string()];
    args.extend(topic.iter().cloned());
    args.push("--help".into());
    match Cli::try_parse_from(args) {
        // the help, on standard output, exit 0; or the error of a wrong subcommand name
        Err(e) => e.exit(),
        Ok(_) => unreachable!("--help always ends the parse"),
    }
}

#[derive(Subcommand)]
enum ModCmd {
    /// Rewrite .rbm mods so that they need no RB20FUL.DAT: orb then loads them with the 2047 key
    /// bytes it embeds, and the original ReBirth loads them unchanged (it reads the same bytes
    /// of its own RB20FUL.DAT). Needs the key file, unless every mod is already recrypted (such
    /// a mod is checked and copied unchanged). This is the only orb command that reads
    /// RB20FUL.DAT: render, compare and play load recrypted mods only.
    ///
    /// The key file must be the 2001 reissue CD's: its SHA-256 is checked once per run, before
    /// anything is written (another edition is not supported yet). Every decrypted sample must
    /// parse as AIFF and every JPEG must start with FF D8, else that mod is not written.
    ///
    /// One mod: `orb mod recrypt IN.rbm -o OUT.rbm`. Several mods or folders (every .rbm in a
    /// folder): `orb mod recrypt IN.rbm... DIR... -o OUTDIR`, which writes the mods under their
    /// names; OUTDIR must not be an input folder. A mod that fails does not stop the others;
    /// the summary lists the failures and the exit code is 1 if any failed.
    ///
    /// `--iso CD.iso` reads RB20FUL.DAT from the ReBirth CD image itself (nothing is extracted);
    /// with no input mod, the four mods shipped on the CD (inside its installer) are recrypted
    /// into the folder given with -o.
    Recrypt {
        /// The mods (.rbm files) and folders of them. None with --iso: the CD's shipped mods.
        #[arg(required_unless_present = "iso")]
        inputs: Vec<PathBuf>,
        /// The recrypted mod to write (one input file, a path ending in .rbm), else the folder
        /// to write the mods into (created).
        #[arg(short, long)]
        output: PathBuf,
        /// Overwrite output files that exist.
        #[arg(long)]
        force: bool,
        /// The CD's RB20FUL.DAT. Search order: this option, the ORB_RB20FUL environment
        /// variable, then an RB20FUL.DAT in the folder of the input mod (or its parent), next
        /// to the orb binary, or in the usual install locations on Windows.
        #[arg(long, value_name = "PATH", conflicts_with = "iso")]
        rb20ful: Option<PathBuf>,
        /// The ReBirth 2.01 CD as an ISO 9660 image (.iso). RB20FUL.DAT is read from its root.
        /// Its SHA-256 is checked as for --rb20ful.
        #[arg(long, value_name = "CD.iso")]
        iso: Option<PathBuf>,
    },
    /// Build the standard mod: the original's built-in kit (the 46 samples of ReBirth.dll) and
    /// panel (the bitmaps of Rebirth.exe) as a recrypted .rbm named "Standard ReBirth". orb
    /// embeds the one it was built with (assets/Standard.rbm, from the CD's Rebirth.exe), so
    /// render, compare and play need no ReBirth file; this command rebuilds it. It is the only
    /// orb command that reads ReBirth.dll and Rebirth.exe.
    ///
    /// `--iso CD.iso` reads both files from the installer on the ReBirth CD image (nothing is
    /// extracted); the result is byte for byte assets/Standard.rbm.
    PackStandard {
        /// The ReBirth 2.01 ReBirth.dll. Search order: this option, then a ReBirth.dll next to
        /// the orb binary, then the usual install locations on Windows.
        #[arg(long, value_name = "PATH", conflicts_with = "iso")]
        rebirth_dll: Option<PathBuf>,
        /// The ReBirth 2.01 Rebirth.exe, which holds the panel bitmaps. Default: the
        /// Rebirth.exe next to the ReBirth.dll.
        #[arg(long, value_name = "PATH", conflicts_with = "iso")]
        rebirth_exe: Option<PathBuf>,
        /// The ReBirth 2.01 CD as an ISO 9660 image (.iso): ReBirth.dll and Rebirth.exe are
        /// read from the CABs inside "Install ReBirth RB-338.exe" and checked by SHA-256.
        #[arg(long, value_name = "CD.iso")]
        iso: Option<PathBuf>,
        /// The mod to write.
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
    },
    /// Build "(1.x) Standard ReBirth": ReBirth 1.5's own panel (the bitmaps of its ReBirth.exe)
    /// as a recrypted pre-2.0 mod: 50 panel JPEGs at the exe's sizes and the about screen as
    /// the splash, no samples (1.5's equal 2.01's). The classic skin draws a mod named
    /// "(1.x) ..." with ReBirth 1.x's panel. The result is the same byte for byte for the same
    /// exe.
    #[command(name = "pack-standard-1x")]
    PackStandard1x {
        /// ReBirth 1.5's ReBirth.exe.
        #[arg(long, value_name = "PATH")]
        rebirth_exe: PathBuf,
        /// The mod to write.
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
    },
    /// Convert a ReBirth 1.x mod (its patched ReBirth 1.x .exe, read as data, never run) into a
    /// recrypted .rbm: the 50 panel bitmaps as JPEGs at the exe's own sizes (no scaling), the
    /// about screen as the splash, the 808's samples and the startup sound byte for byte. The
    /// mod's name, description, version, URLs and other files (Demo.rbs) come from --like, an
    /// earlier conversion of the same mod. tools/rb1x_mods.py runs it over an archive of
    /// 1.x mods.
    #[command(name = "pack-1x")]
    Pack1x {
        /// The 1.x mod's .exe.
        #[arg(long, value_name = "PATH")]
        exe: PathBuf,
        /// The recrypted mod whose INFO, HEAD and other files the result keeps.
        #[arg(long, value_name = "MOD.rbm")]
        like: PathBuf,
        /// The mod to write.
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
    },
    /// Unpack a recrypted .rbm mod into a folder: every embedded file under its own name
    /// (decrypted) and mod.toml, which holds the mod's name, version, description, URLs and
    /// the file order. Does not read RB20FUL.DAT; a mod that is not recrypted must go through
    /// `orb mod recrypt` first.
    Unpack {
        /// The recrypted mod.
        input: PathBuf,
        /// The folder to write; it must be empty or new unless --force is given.
        #[arg(short, long, value_name = "DIR")]
        output: PathBuf,
        /// Write into a folder that is not empty. Nothing is deleted; a file already there with
        /// the name of one of the mod's files is replaced, but a file of the mod never replaces
        /// another file of the mod (that clash is an error).
        #[arg(long)]
        force: bool,
    },
    /// Pack a folder made by `orb mod unpack` (mod.toml and the files it lists) into a recrypted
    /// .rbm that orb loads without RB20FUL.DAT and the original ReBirth loads with its own. A
    /// listed file that is missing, a file in the folder that mod.toml does not list, more
    /// than 199 files and a too long INFO field are errors.
    Pack {
        /// The folder with mod.toml.
        input: PathBuf,
        /// The mod to write.
        #[arg(short, long, value_name = "MOD.rbm")]
        output: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Cmd::Render {
            input,
            output,
            quality,
            range,
            idle_blocks,
            mod_dir,
            mod_file,
            standard_kit,
        } => render(
            &input,
            &output,
            quality,
            range.as_deref(),
            idle_blocks,
            ModOpts {
                mod_file,
                mod_dir,
                standard_kit,
            },
        ),
        Cmd::Play { args } => return play(&args),
        Cmd::Info {
            input,
            mod_dir,
            json,
        } => orb_cli::info::run(
            &input,
            &ModOpts {
                mod_dir,
                ..Default::default()
            },
            json,
        )
        .map(|out| print!("{out}")),
        Cmd::Levels {
            input,
            range,
            steps,
            solo,
            sections,
            tempo,
            idle_blocks,
            mod_dir,
            mod_file,
            standard_kit,
            json,
        } => range
            .as_deref()
            .map(parse_range)
            .transpose()
            .and_then(|range| {
                levels::run(&levels::Args {
                    input,
                    range,
                    steps,
                    solo,
                    sections,
                    tempo,
                    idle_blocks,
                    mods: ModOpts {
                        mod_file,
                        mod_dir,
                        standard_kit,
                    },
                    json,
                })
            })
            .map(|out| print!("{out}")),
        Cmd::ToJson { input, output } => {
            orb_cli::songjson::to_json(&input).and_then(|text| match output {
                Some(o) => orb_cli::fs::write(&o, text.as_bytes())
                    .map_err(|e| fail(1, format!("{}: cannot write: {e}", o.display()))),
                None => {
                    print!("{text}");
                    Ok(())
                }
            })
        }
        Cmd::FromJson {
            input,
            output,
            merge_onto,
            check,
        } => orb_cli::songjson::convert(&input, merge_onto.as_deref()).and_then(|bytes| {
            match (check, output) {
                (false, Some(o)) => orb_cli::fs::write(&o, &bytes)
                    .map_err(|e| fail(1, format!("{}: cannot write: {e}", o.display()))),
                _ => {
                    eprintln!("{}: valid", input.display());
                    Ok(())
                }
            }
        }),
        Cmd::Compare {
            names,
            reference,
            manifest,
            sets,
            idle_blocks,
            mod_dir,
            mod_file,
            standard_kit,
        } => compare::run(&compare::Args {
            names,
            reference,
            manifest,
            sets,
            idle_blocks,
            mods: ModOpts {
                mod_file,
                mod_dir,
                standard_kit,
            },
        })
        .and_then(|equal| {
            if equal {
                Ok(())
            } else {
                Err(Fail(1, "some songs differ from their references".into()))
            }
        }),
        Cmd::WebIndex {
            songs,
            mods,
            songs_commit,
            mods_commit,
            songs_part,
            mods_part,
            write_songs_part,
            write_mods_part,
            output,
            output_v1,
        } => web_index(
            songs,
            mods,
            songs_part,
            mods_part,
            (write_songs_part, write_mods_part),
            (songs_commit, mods_commit),
            (output, output_v1),
        ),
        Cmd::Mod(ModCmd::Recrypt {
            inputs,
            output,
            force,
            rb20ful,
            iso,
        }) => recrypt(&inputs, &output, rb20ful, iso, force),
        Cmd::Mod(ModCmd::PackStandard {
            rebirth_dll,
            rebirth_exe,
            iso,
            output,
        }) => match iso {
            Some(iso) => pack_standard_iso(&iso, &output),
            None => pack_standard(rebirth_dll.as_deref(), rebirth_exe.as_deref(), &output),
        },
        Cmd::Mod(ModCmd::PackStandard1x {
            rebirth_exe,
            output,
        }) => pack_standard_1x(&rebirth_exe, &output),
        Cmd::Mod(ModCmd::Pack1x { exe, like, output }) => pack_1x(&exe, &like, &output),
        Cmd::Mod(ModCmd::Unpack {
            input,
            output,
            force,
        }) => modcmd::unpack(&input, &output, force),
        Cmd::Mod(ModCmd::Pack { input, output }) => modcmd::pack(&input, &output),
        Cmd::Help { topic } => help(&topic),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, msg)) => {
            eprintln!("orb: error: {msg}");
            ExitCode::from(code)
        }
    }
}

fn parse_range(s: &str) -> Result<(u32, u32), Fail> {
    let bad = || {
        fail(
            2,
            format!("--range {s:?}: expected START:END in bars, e.g. 0:4"),
        )
    };
    let (a, b) = s.split_once(':').ok_or_else(bad)?;
    let a: u32 = a.trim().parse().map_err(|_| bad())?;
    let b: u32 = b.trim().parse().map_err(|_| bad())?;
    if a >= b {
        return Err(fail(2, format!("--range {s:?}: START must be below END")));
    }
    if b.saturating_mul(TICKS_PER_BAR) > MAX_TICK {
        return Err(fail(
            2,
            format!(
                "--range {s:?}: END is past bar {}",
                MAX_TICK / TICKS_PER_BAR
            ),
        ));
    }
    Ok((a * TICKS_PER_BAR, b * TICKS_PER_BAR))
}

/// The ReBirth.dll `orb mod pack-standard` reads, in the order: the `--rebirth-dll` path (which
/// must exist), a ReBirth.dll next to the orb binary, then the Windows install locations. An
/// explicit choice is never second-guessed by a search.
fn locate_rebirth_dll(explicit: Option<&Path>) -> Result<PathBuf, Fail> {
    if let Some(p) = explicit {
        return if p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(fail(
                1,
                format!("--rebirth-dll {}: no such file", p.display()),
            ))
        };
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(d);
    }
    if cfg!(windows) {
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(pf) = std::env::var_os(var) {
                let pf = PathBuf::from(pf);
                dirs.push(pf.join("Propellerhead").join("ReBirth"));
                dirs.push(pf.join("ReBirth RB-338"));
            }
        }
        dirs.push(PathBuf::from(
            r"C:\Program Files (x86)\Propellerhead\ReBirth",
        ));
        dirs.push(PathBuf::from(r"C:\ReBirth RB-338"));
    }
    for d in dirs {
        for name in ["ReBirth.dll", "Rebirth.dll", "rebirth.dll"] {
            let p = d.join(name);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err(fail(
        1,
        "no ReBirth.dll found. Pass --rebirth-dll PATH, or put it next to the orb binary",
    ))
}

/// The Rebirth.exe `orb mod pack-standard` reads: `--rebirth-exe` (which must exist), else the
/// Rebirth.exe in the folder of the ReBirth.dll.
fn locate_rebirth_exe(explicit: Option<&Path>, dll: &Path) -> Result<PathBuf, Fail> {
    if let Some(p) = explicit {
        return if p.is_file() {
            Ok(p.to_path_buf())
        } else {
            Err(fail(
                1,
                format!("--rebirth-exe {}: no such file", p.display()),
            ))
        };
    }
    let dir = dll.parent().unwrap_or(Path::new("."));
    ["Rebirth.exe", "ReBirth.exe", "rebirth.exe", "REBIRTH.EXE"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            fail(
                1,
                format!(
                    "no Rebirth.exe next to {} (it holds the panel bitmaps). \
                     Pass --rebirth-exe PATH",
                    dll.display()
                ),
            )
        })
}

/// `orb mod pack-standard`: the built-in kit and panel as a recrypted mod (task-036).
fn pack_standard(dll: Option<&Path>, exe: Option<&Path>, output: &Path) -> Result<(), Fail> {
    let dll = locate_rebirth_dll(dll)?;
    let exe = locate_rebirth_exe(exe, &dll)?;
    let read = |p: &Path| {
        std::fs::read(p).map_err(|e| fail(1, format!("{}: cannot read: {e}", p.display())))
    };
    write_standard(
        &read(&dll)?,
        &read(&exe)?,
        &dll.display().to_string(),
        &exe.display().to_string(),
        output,
    )
}

/// `orb mod pack-standard --iso`: ReBirth.dll and Rebirth.exe from the CD image's installer.
fn pack_standard_iso(iso: &Path, output: &Path) -> Result<(), Fail> {
    use orb_cli::cd;
    let mut cd_image = cd::CdImage::open(iso).map_err(|m| fail(1, m))?;
    let inst = cd_image.installer().map_err(|m| fail(1, m))?;
    let dll = cd::read_checked(&inst, "ReBirth.dll", cd::DLL_SHA256).map_err(|m| fail(1, m))?;
    let exe = cd::read_checked(&inst, "Rebirth.exe", cd::EXE_SHA256).map_err(|m| fail(1, m))?;
    let at = |n: &str| format!("{}:{n}", iso.display());
    write_standard(&dll, &exe, &at("ReBirth.dll"), &at("Rebirth.exe"), output)
}

fn write_standard(
    dll: &[u8],
    exe: &[u8],
    dll_name: &str,
    exe_name: &str,
    output: &Path,
) -> Result<(), Fail> {
    let built = rbm::standard::build(dll, exe)
        .map_err(|e| fail(1, format!("{e} (from {dll_name} and {exe_name})")))?;
    std::fs::write(output, &built.bytes)
        .map_err(|e| fail(1, format!("{}: cannot write: {e}", output.display())))?;
    eprintln!(
        "orb: {}: the standard mod \"{}\": {} samples from {}, {} panel bitmaps from {}, {} bytes",
        output.display(),
        rbm::standard::NAME,
        orb_engine::samples::COUNT,
        dll_name,
        built.jpegs,
        exe_name,
        built.bytes.len()
    );
    Ok(())
}

/// `orb mod pack-standard-1x`: ReBirth 1.5's panel as the 1.x mod "(1.x) Standard ReBirth"
/// (task-368).
fn pack_standard_1x(exe: &Path, output: &Path) -> Result<(), Fail> {
    let bytes =
        std::fs::read(exe).map_err(|e| fail(1, format!("{}: cannot read: {e}", exe.display())))?;
    let built = orb_cli::mod1x::build_standard(&bytes)
        .map_err(|e| fail(1, format!("{e} (from {})", exe.display())))?;
    std::fs::write(output, &built.bytes)
        .map_err(|e| fail(1, format!("{}: cannot write: {e}", output.display())))?;
    eprintln!(
        "orb: {}: the mod \"{}\": {} JPEGs (the panel bitmaps and the splash) from {}, {} bytes",
        output.display(),
        orb_cli::mod1x::NAME,
        built.jpegs,
        exe.display(),
        built.bytes.len()
    );
    Ok(())
}

/// `orb mod pack-1x`: a ReBirth 1.x mod's exe as a recrypted 1.x mod, with the INFO and the
/// other files of an earlier conversion (task-368).
fn pack_1x(exe: &Path, like: &Path, output: &Path) -> Result<(), Fail> {
    let bytes =
        std::fs::read(exe).map_err(|e| fail(1, format!("{}: cannot read: {e}", exe.display())))?;
    let rbm = orb_cli::render::read_mod(like)?;
    let table = rbm::KeyTable::embedded(&rbm)
        .filter(|t| rbm.all_covered(t))
        .ok_or_else(|| fail(1, format!("{}: the mod is not recrypted", like.display())))?;
    let u =
        rbm::pack::unpack(&rbm, &table).map_err(|e| fail(1, format!("{}: {e}", like.display())))?;
    let built = orb_cli::mod1x::build(&bytes, &u)
        .map_err(|e| fail(1, format!("{}: {e}", exe.display())))?;
    std::fs::write(output, &built.bytes)
        .map_err(|e| fail(1, format!("{}: cannot write: {e}", output.display())))?;
    let odd: Vec<String> = built
        .sizes
        .iter()
        .map(|(id, s)| format!("{id} {}x{}", s[0], s[1]))
        .collect();
    eprintln!(
        "orb: {}: the mod \"{}\": {} JPEGs and {} samples from {}, {} bytes{}",
        output.display(),
        u.manifest.info.name,
        built.jpegs,
        built.samples,
        exe.display(),
        built.bytes.len(),
        if odd.is_empty() {
            String::new()
        } else {
            format!("; sizes other than ReBirth 1.5's: {}", odd.join(", "))
        }
    );
    Ok(())
}

fn render(
    input: &Path,
    output: &Path,
    quality: f32,
    range: Option<&str>,
    idle_blocks: u32,
    mods: ModOpts,
) -> Result<(), Fail> {
    let format =
        Format::from_extension(output.extension().and_then(|e| e.to_str())).ok_or_else(|| {
            fail(
                2,
                format!(
                    "{}: the output extension must be .wav, .flac or .ogg",
                    output.display()
                ),
            )
        })?;
    if !(-0.2..=1.0).contains(&quality) {
        return Err(fail(
            2,
            format!("--quality {quality}: expected -0.2 to 1.0"),
        ));
    }
    let range = range.map(parse_range).transpose()?;

    let mut song = load_song(input)?;
    if let Some((start, end)) = range {
        song.globals.loop_start = start;
        song.globals.loop_end = end;
    }
    warn_unsupported(&song);
    let label = input.display().to_string();
    Renderer::new(mods).render_to_file(&label, &song, idle_blocks, format, quality, output)
}

/// The `orb-play` executable of the running `orb`: in its folder, symlinks resolved, with the
/// platform's suffix. Never looked up on PATH, so an `orb-play` of another version is not run.
fn play_exe(orb: &Path) -> PathBuf {
    let orb = orb.canonicalize().unwrap_or_else(|_| orb.to_path_buf());
    let dir = orb.parent().unwrap_or(Path::new("."));
    dir.join(format!("orb-play{}", std::env::consts::EXE_SUFFIX))
}

/// `orb play ARGS...`: runs `orb-play` from orb's own folder with the arguments unchanged and
/// the standard streams inherited, and returns its exit code. Exit code 3 when it is not there.
fn play(args: &[std::ffi::OsString]) -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(orb) => play_exe(&orb),
        Err(e) => {
            eprintln!("orb: error: orb play: cannot find orb's own path: {e}");
            return ExitCode::from(3);
        }
    };
    if !exe.is_file() {
        eprintln!(
            "orb: error: orb play needs orb-play next to orb: {} not found",
            exe.display()
        );
        return ExitCode::from(3);
    }
    // Ctrl+C reaches both programs from the terminal: orb ignores it and waits for orb-play,
    // which stops itself (and exits at once on the second one).
    let _ = ctrlc::set_handler(|| {});
    match std::process::Command::new(&exe).args(args).status() {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(code as u8),
            // killed by a signal (no code): the shell's 128 + signal
            None => ExitCode::from(status_signal(&status)),
        },
        Err(e) => {
            eprintln!("orb: error: orb play: cannot run {}: {e}", exe.display());
            ExitCode::from(3)
        }
    }
}

#[cfg(unix)]
fn status_signal(status: &std::process::ExitStatus) -> u8 {
    use std::os::unix::process::ExitStatusExt;
    128u8.wrapping_add(status.signal().unwrap_or(0) as u8)
}

#[cfg(not(unix))]
fn status_signal(_: &std::process::ExitStatus) -> u8 {
    1
}

/// `orb mod recrypt`: rewrites mods to need only the key bytes orb embeds (task-059, task-064).
fn recrypt(
    inputs: &[PathBuf],
    output: &Path,
    rb20ful: Option<PathBuf>,
    iso: Option<PathBuf>,
    force: bool,
) -> Result<(), Fail> {
    let report = orb_cli::recrypt::run(&orb_cli::recrypt::Options {
        inputs,
        output,
        rb20ful: rb20ful.as_deref(),
        iso: iso.as_deref(),
        force,
        expected_sha256: rbm::embedded::DAT_SHA256,
    })?;
    eprintln!("orb: {}", report.summary());
    match report.failed() {
        0 => Ok(()),
        n => Err(fail(
            1,
            format!("{n} of {} mods failed", report.results.len()),
        )),
    }
}

/// `orb web-index` (docs/web.md section 8): the index, or with a `--write-*-part` option the part
/// of one collection that the Pages workflow caches (task-322).
fn web_index(
    songs: Option<PathBuf>,
    mods: Option<PathBuf>,
    songs_part: Option<PathBuf>,
    mods_part: Option<PathBuf>,
    write: (Option<PathBuf>, Option<PathBuf>),
    commits: (Option<String>, Option<String>),
    output: (Option<PathBuf>, Option<PathBuf>),
) -> Result<(), Fail> {
    use orb_cli::webindex::{self, Source};
    let put = |path: &PathBuf, text: String| {
        std::fs::write(path, text)
            .map_err(|e| fail(1, format!("{}: cannot write: {e}", path.display())))
    };
    if write.0.is_some() || write.1.is_some() {
        if let (Some(dir), Some(out)) = (&songs, &write.0) {
            put(out, webindex::songs_part(dir)?.to_json())?;
        }
        if let (Some(dir), Some(out)) = (&mods, &write.1) {
            put(out, webindex::mods_part(dir)?.to_json())?;
        }
        return Ok(());
    }
    fn source<'a>(dir: &'a Option<PathBuf>, part: &'a Option<PathBuf>) -> Source<'a> {
        match (dir, part) {
            (Some(d), _) => Source::Dir(d),
            (None, Some(p)) => Source::Part(p),
            (None, None) => unreachable!("clap requires one"),
        }
    }
    let opts = webindex::Options {
        songs: source(&songs, &songs_part),
        mods: source(&mods, &mods_part),
        songs_commit: commits.0.as_deref(),
        mods_commit: commits.1.as_deref(),
    };
    let out = match &output.1 {
        Some(v1) => {
            let (v2, text1) = webindex::build_both(&opts)?;
            put(v1, text1)?;
            v2
        }
        None => webindex::build(&opts)?,
    };
    put(&output.0.expect("clap requires --output"), out)
}
