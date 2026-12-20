//! A stand-in for `orb-play` in the tests of `orb play` (`tests/play.rs`, which compiles this
//! file with rustc): prints its arguments, one per line, to standard output, writes a line to
//! standard error and exits with the code after a `--exit` argument (0 without one).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for a in &args {
        println!("{a}");
    }
    eprintln!("stub-stderr");
    let code = args
        .iter()
        .position(|a| a == "--exit")
        .and_then(|i| args.get(i + 1))
        .and_then(|c| c.parse::<i32>().ok())
        .unwrap_or(0);
    std::process::exit(code);
}
