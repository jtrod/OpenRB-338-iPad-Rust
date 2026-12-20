//! `orb-play`: plays a song through the default audio output device with the real-time player
//! (`orb-player`), for listening (no UI). It is what `orb play` of the `orb` tool runs, from its
//! own folder; `orb` itself needs no audio libraries.
//!
//! Exit codes as `orb`'s: 0 success, 1 the song or the audio output failed (unreadable, invalid,
//! no device, a lost device), 2 a usage error (bad arguments).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use orb_cli::mods::ModOpts;
use orb_cli::render::{Renderer, load_song};
use orb_cli::{Fail, fail};
use orb_engine::song::{MAX_TICK, TICKS_PER_BAR};

/// Play a song through the default audio output device with the real-time player, for
/// listening (no UI): from its song position (or --bar) until the song stops (or Ctrl+C).
/// A song in pattern mode plays its patterns until --seconds. A stream error that the sound
/// survives is only logged (one line a second); a lost device, or no sound for 500 ms after
/// an error, ends the play with an error. Under WSL the audio goes through WSLg's
/// PulseAudio: ALSA's default device needs the pulse plugin (libasound2-plugins).
#[derive(Parser)]
#[command(
    name = "orb-play",
    bin_name = "orb-play",
    about = "ReBirth RB-338 engine reimplementation: the real-time player"
)]
struct Cli {
    /// The song, an .rbs file.
    input: PathBuf,
    /// Start at this bar, counted from 0 as in `orb render --range`.
    #[arg(long, value_name = "N")]
    bar: Option<u32>,
    /// Stop after this many seconds.
    #[arg(long, value_name = "S")]
    seconds: Option<f64>,
    /// The folder of .rbm mods, as in `orb render`.
    #[arg(long, value_name = "DIR")]
    mod_dir: Option<PathBuf>,
    /// Use this .rbm mod whatever mod the song names.
    #[arg(long = "mod", value_name = "FILE")]
    mod_file: Option<PathBuf>,
    /// When the song's mod is not found, play with the built-in kit, as in `orb render`.
    #[arg(long)]
    standard_kit: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mods = ModOpts {
        mod_file: cli.mod_file,
        mod_dir: cli.mod_dir,
        standard_kit: cli.standard_kit,
    };
    match play(&cli.input, cli.bar, cli.seconds, mods) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, msg)) => {
            eprintln!("orb: error: {msg}");
            ExitCode::from(code)
        }
    }
}

/// The song in the real-time player (`orb-player`) on the default output device.
fn play(input: &Path, bar: Option<u32>, seconds: Option<f64>, mods: ModOpts) -> Result<(), Fail> {
    use orb_player::{Command, Player};
    if let Some(s) = seconds
        && (s.is_nan() || s <= 0.0)
    {
        return Err(fail(
            2,
            format!("--seconds {s}: expected a positive number"),
        ));
    }
    if let Some(b) = bar
        && b.saturating_mul(TICKS_PER_BAR) >= MAX_TICK
    {
        return Err(fail(2, format!("--bar {b}: past the last bar")));
    }
    let song = load_song(input)?;
    let label = input.display().to_string();
    let mut r = Renderer::new(mods);
    let samples = r.samples(&label, &song)?;
    let (mut player, audio) = Player::new(r.tables.clone(), samples.clone());
    let queue = |_| fail(1, "the player's command queue is full");
    player.load(&song, samples).map_err(|e| match e {
        // the exe's alert text, then the numbers
        orb_player::LoadError::Refused(r) => fail(1, format!("{label}: {r}")),
        e @ orb_player::LoadError::Queue(_) => fail(1, e.to_string()),
    })?;
    if let Some(b) = bar {
        player
            .send(Command::Locate(b * TICKS_PER_BAR))
            .map_err(queue)?;
    }
    player.send(Command::Play).map_err(queue)?;
    let stream =
        orb_player::output::start(audio).map_err(|e| fail(1, format!("audio output: {e}")))?;
    eprintln!(
        "orb: playing {label} on {} ({} Hz{}, {} channels, {}, {}); Ctrl+C stops",
        stream.device,
        stream.config.sample_rate,
        if stream.resampled {
            ", resampled from 44100"
        } else {
            ""
        },
        stream.config.channels,
        stream.format,
        stream.buffer_text()
    );
    let stats = stream.stats();
    let exit_line = |_: &orb_player::output::Stream| {
        eprintln!("orb: audio callbacks: {}", stats.snapshot().summary());
    };
    // The first Ctrl+C ends the loop below (with the exit line); a second one kills the process.
    let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = interrupted.clone();
    let _ = ctrlc::set_handler(move || {
        if flag.swap(true, std::sync::atomic::Ordering::SeqCst) {
            std::process::exit(130);
        }
    });
    let start = std::time::Instant::now();
    let mut started = false;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        player.collect_garbage();
        // an error alone does not stop the song; a lost device or a stall does (Health)
        if let Some(why) = stream.failure() {
            eprintln!();
            exit_line(&stream);
            return Err(fail(1, why));
        }
        let s = *player.snapshot();
        started |= s.playing;
        if s.song_mode {
            eprint!("\rbar {:4}", s.tick / TICKS_PER_BAR as i32 + 1);
        }
        if interrupted.load(std::sync::atomic::Ordering::SeqCst)
            || (started && !s.playing)
            || seconds.is_some_and(|t| start.elapsed().as_secs_f64() >= t)
        {
            break;
        }
    }
    eprintln!();
    exit_line(&stream);
    drop(stream);
    Ok(())
}
