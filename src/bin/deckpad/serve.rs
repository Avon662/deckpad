//! `deckpad serve`: be the controller. Runs as root, started by the window
//! through sudo (see service.rs), and reports to it over stdout in the
//! `deckpad::status` line format. Logs go to stderr.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use deckpad::status::Message;

pub const USAGE: &str = "\
USAGE: sudo deckpad serve [--mode edge|plain] [--stdin]

  --mode   edge (default): a DualSense Edge, with back paddles and Fn buttons
           plain: a regular DualSense
  --stdin  stop when stdin closes (how the window stops it)

Set RUST_LOG=debug for verbose logs.";

/// Writes one message to stdout. A closed pipe means the window is gone, so
/// that stops us too.
fn send(m: &Message, stop: &AtomicBool) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{}", m.to_line()).and_then(|_| out.flush()).is_err() {
        stop.store(true, Ordering::Relaxed);
    }
}

pub fn main(args: &[String]) -> i32 {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let mut edge = true;
    let mut watch_stdin = false;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--mode" => match args.next().map(String::as_str) {
                Some("edge") => edge = true,
                Some("plain") => edge = false,
                other => {
                    eprintln!("--mode takes edge or plain, not {other:?}");
                    return 2;
                }
            },
            "--plain" => edge = false,
            "--stdin" => watch_stdin = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            other => {
                eprintln!("unknown option {other}\n\n{USAGE}");
                return 2;
            }
        }
    }

    let stop = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT, signal_hook::consts::SIGHUP] {
        let _ = signal_hook::flag::register(signal, stop.clone());
    }
    if watch_stdin {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut sink = [0u8; 64];
            let mut input = std::io::stdin();
            while matches!(input.read(&mut sink), Ok(n) if n > 0) {}
            log::info!("the window closed our stdin; stopping");
            stop.store(true, Ordering::Relaxed);
        });
    }

    // A panic still unwinds through deckpad::serve::run, whose cleanup puts
    // the port back; this just tells the window why we stopped.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".into());
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", Message::Error(format!("deckpad serve crashed: {what}{at}")).to_line());
        let _ = out.flush();
    }));

    send(&Message::Hello(env!("CARGO_PKG_VERSION").into()), &stop);
    let report = |s| send(&Message::Status(s), &stop);
    match deckpad::serve::run(edge, &stop, &report) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("{e:#}");
            send(&Message::Error(format!("{e:#}")), &stop);
            1
        }
    }
}
