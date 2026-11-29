//! Watches the system volume so the blanked screen can wake on the Deck's
//! volume buttons. In Game Mode Steam takes those keys and changes the
//! volume itself, so the window never sees them; the change shows up here.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How often to look while armed.
const POLL: Duration = Duration::from_millis(200);

pub struct VolumeWatch {
    armed: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
}

/// The volume and mute state as the mixer prints them, or None if there is
/// no mixer to ask.
fn read() -> Option<String> {
    let run = |cmd: &str, args: &[&str]| {
        let out = Command::new(cmd)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).or_else(|| {
        let v = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
        let m = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
        Some(v + &m)
    })
}

impl VolumeWatch {
    pub fn start() -> VolumeWatch {
        let armed = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(AtomicBool::new(false));
        let (a, c) = (armed.clone(), changed.clone());
        std::thread::Builder::new()
            .name("volume".into())
            .spawn(move || {
                let mut base: Option<String> = None;
                loop {
                    if a.load(Ordering::Relaxed) {
                        let now = read();
                        match (&base, now) {
                            (None, now) => base = now,
                            (Some(b), Some(now)) if *b != now => {
                                c.store(true, Ordering::Relaxed);
                                base = Some(now);
                            }
                            _ => {}
                        }
                    } else {
                        base = None;
                    }
                    std::thread::sleep(POLL);
                }
            })
            .ok();
        VolumeWatch { armed, changed }
    }

    /// Starts watching from the current volume.
    pub fn arm(&self) {
        self.changed.store(false, Ordering::Relaxed);
        self.armed.store(true, Ordering::Relaxed);
    }

    pub fn disarm(&self) {
        self.armed.store(false, Ordering::Relaxed);
    }

    /// True once after the volume moved while armed.
    pub fn take_change(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}
