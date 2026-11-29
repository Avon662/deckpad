//! Starting and stopping the controller, and what it's doing.
//!
//! Being the controller needs root (it rewires the USB port), the window
//! doesn't, so Start runs the installed copy of this same binary as
//! `sudo -n /home/.deckpad/deckpad serve --mode edge --stdin`; install.sh
//! allows exactly that without a password. It reports over its stdout (see
//! `deckpad::status`) and stops when its stdin closes, which happens on Stop
//! and also, by itself, if the window exits or crashes: the USB port never
//! gets left behind in device mode.

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use deckpad::status::{Message, Status};

/// The root-owned copy install.sh puts in place. It must not be writable by
/// the `deck` user, or the sudo rule would be a free root shell.
pub const INSTALLED: &str = "/home/.deckpad/deckpad";

/// How long a stopping controller gets to give the USB port back on quit.
const QUIT_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// install.sh hasn't been run, so there's nothing to start.
    NotInstalled,
    Stopped,
    Starting,
    /// Running, cable not plugged in (or the PC isn't reading it yet).
    Waiting,
    Connected {
        poll_hz: u32,
    },
    Failed(String),
}

/// What a running `serve` has told us so far.
#[derive(Default)]
struct Heard {
    hello: Option<String>,
    status: Option<Status>,
    error: Option<String>,
    /// Its last few log lines, for when it dies without saying why.
    log: VecDeque<String>,
}

/// One `sudo deckpad serve`.
struct Helper {
    child: Child,
    /// Dropping this is the stop signal.
    stdin: Option<ChildStdin>,
    heard: Arc<Mutex<Heard>>,
}

impl Helper {
    fn spawn(edge: bool) -> Result<Helper, String> {
        let mode = if edge { "edge" } else { "plain" };
        let mut child = Command::new("sudo")
            .args(["-n", INSTALLED, "serve", "--mode", mode, "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("couldn't run sudo: {e}"))?;
        let heard = Arc::new(Mutex::new(Heard::default()));
        let (out, err) = (child.stdout.take(), child.stderr.take());
        if let Some(out) = out {
            let heard = heard.clone();
            thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let mut h = heard.lock().unwrap();
                    match Message::parse(&line) {
                        Some(Message::Hello(v)) => h.hello = Some(v),
                        Some(Message::Status(s)) => h.status = Some(s),
                        Some(Message::Error(e)) => h.error = Some(e),
                        None => {}
                    }
                }
            });
        }
        if let Some(err) = err {
            let heard = heard.clone();
            thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    eprintln!("deckpad serve: {line}");
                    let mut h = heard.lock().unwrap();
                    h.log.push_back(line);
                    if h.log.len() > 8 {
                        h.log.pop_front();
                    }
                }
            });
        }
        Ok(Helper {
            stdin: child.stdin.take(),
            child,
            heard,
        })
    }

    fn stop(&mut self) {
        self.stdin = None;
    }

    /// Why it exited: what it said, else its last log line, else the code.
    fn exit_reason(&self, code: Option<i32>) -> String {
        let h = self.heard.lock().unwrap();
        if let Some(e) = &h.error {
            return e.clone();
        }
        let last = h.log.iter().rev().find(|l| !l.trim().is_empty());
        match last {
            // sudo's own complaint when the rule isn't there.
            Some(l) if l.contains("password is required") => {
                "sudo wants a password. Run install.sh again.".into()
            }
            Some(l) => l.trim().to_string(),
            None => format!("deckpad serve exited ({})", code.map_or("signal".into(), |c| c.to_string())),
        }
    }
}

pub struct Service {
    pub edge: bool,
    /// The controller we want running, if any.
    current: Option<Helper>,
    /// Stopped ones still giving the USB port back. A new one can't start
    /// until they're gone: they share the port.
    leaving: Vec<Helper>,
    /// Start once `leaving` is empty (a mode switch, or Start right after Stop).
    queued: bool,
    error: Option<String>,
    installed: bool,
    /// Scripted instead of real, for previews: when "start" was pressed.
    demo: Option<Option<f32>>,
}

impl Service {
    pub fn new(edge: bool) -> Service {
        Service {
            edge,
            current: None,
            leaving: Vec::new(),
            queued: false,
            error: None,
            installed: Path::new(INSTALLED).exists(),
            demo: None,
        }
    }

    pub fn demo(edge: bool) -> Service {
        Service {
            demo: Some(None),
            installed: true,
            ..Service::new(edge)
        }
    }

    pub fn running(&self) -> bool {
        match self.demo {
            Some(at) => at.is_some(),
            None => self.current.is_some() || self.queued,
        }
    }

    pub fn start(&mut self, t: f32) {
        if !self.installed || self.running() {
            return;
        }
        self.error = None;
        match &mut self.demo {
            Some(at) => *at = Some(t),
            None => {
                self.queued = true;
                self.update();
            }
        }
    }

    pub fn stop(&mut self) {
        self.error = None;
        self.queued = false;
        match &mut self.demo {
            Some(at) => *at = None,
            None => {
                if let Some(mut h) = self.current.take() {
                    h.stop();
                    self.leaving.push(h);
                }
            }
        }
    }

    /// Switches mode; a running controller is restarted in the new one,
    /// which makes the PC see it unplug and come back as the other.
    pub fn set_edge(&mut self, edge: bool, t: f32) {
        if edge == self.edge {
            return;
        }
        self.edge = edge;
        if self.running() {
            self.stop();
            self.start(t);
        }
    }

    /// Stops the controller and waits for it to give the port back, for
    /// quitting. (Exiting would stop it anyway; this waits so the port is
    /// back before the window goes.)
    pub fn stop_now(&mut self) {
        self.stop();
        let deadline = Instant::now() + QUIT_WAIT;
        while !self.leaving.is_empty() && Instant::now() < deadline {
            self.leaving.retain_mut(|h| !matches!(h.child.try_wait(), Ok(Some(_)) | Err(_)));
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn update(&mut self) {
        if self.demo.is_some() {
            return;
        }
        self.leaving.retain_mut(|h| !matches!(h.child.try_wait(), Ok(Some(_)) | Err(_)));
        if let Some(h) = &mut self.current {
            match h.child.try_wait() {
                Ok(None) => {
                    let wrong = h
                        .heard
                        .lock()
                        .unwrap()
                        .hello
                        .clone()
                        .filter(|v| v != env!("CARGO_PKG_VERSION"));
                    if let Some(v) = wrong {
                        self.error = Some(format!(
                            "The installed deckpad is {v}, this is {}. Run install.sh again.",
                            env!("CARGO_PKG_VERSION")
                        ));
                        let mut h = self.current.take().unwrap();
                        h.stop();
                        self.leaving.push(h);
                    }
                }
                Ok(Some(status)) => {
                    self.error = Some(h.exit_reason(status.code()));
                    self.current = None;
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                    self.current = None;
                }
            }
        }
        if self.queued && self.leaving.is_empty() {
            self.queued = false;
            match Helper::spawn(self.edge) {
                Ok(h) => self.current = Some(h),
                Err(e) => self.error = Some(e),
            }
        }
    }

    pub fn link(&self, t: f32) -> Link {
        if !self.installed {
            return Link::NotInstalled;
        }
        if let Some(e) = &self.error {
            return Link::Failed(e.clone());
        }
        if let Some(demo) = self.demo {
            return match demo {
                None => Link::Stopped,
                Some(at) if t - at < 0.7 => Link::Starting,
                Some(at) if t - at < 2.0 => Link::Waiting,
                Some(_) => Link::Connected { poll_hz: 1000 },
            };
        }
        if self.queued {
            return Link::Starting;
        }
        let Some(h) = &self.current else {
            return Link::Stopped;
        };
        match h.heard.lock().unwrap().status {
            Some(s) if s.connected() => Link::Connected { poll_hz: s.poll_hz },
            Some(_) => Link::Waiting,
            None => Link::Starting,
        }
    }
}
