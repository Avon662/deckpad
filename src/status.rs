//! How `deckpad serve` talks to the window that started it: one line per
//! message on its stdout.
//!
//! ```text
//! hello 0.1.0
//! status enabled=1 edge=1 poll_hz=1000 output_reports=0
//! error failed to bind dwc3-pci. Is 'USB Dual Role Device' set to DRD?
//! ```
//!
//! The window runs as the `deck` user and `serve` as root (through sudo), so
//! a pipe between them is the whole interface. Closing `serve`'s stdin tells
//! it to stop.

use std::time::Duration;

/// How often `serve` reports its status.
pub const INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The PC has configured the USB device (it sees a DualSense).
    pub enabled: bool,
    /// Showing up as a DualSense Edge (else a plain DualSense).
    pub edge: bool,
    /// Input reports the PC took in the last second: its poll rate.
    pub poll_hz: u32,
    /// Output reports (rumble, LEDs) received since start.
    pub output_reports: u64,
}

impl Status {
    /// Plugged in and being read: enabled and actually polled. An unplugged
    /// cable doesn't always produce a USB "disable", but polling stops.
    pub fn connected(&self) -> bool {
        self.enabled && self.poll_hz > 0
    }
}

/// Text as it travels: one line (line breaks become spaces), trimmed. Both
/// writing and parsing apply it, so a message reads the same however many
/// times it's passed along.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ").trim().to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// First line: the version, so the window can tell an old install.
    Hello(String),
    Status(Status),
    /// Why it's about to exit.
    Error(String),
}

impl Message {
    pub fn to_line(&self) -> String {
        match self {
            Message::Hello(v) => format!("hello {}", one_line(v)),
            Message::Status(s) => format!(
                "status enabled={} edge={} poll_hz={} output_reports={}",
                s.enabled as u8, s.edge as u8, s.poll_hz, s.output_reports
            ),
            Message::Error(e) => format!("error {}", one_line(e)),
        }
    }

    /// Unknown keys and messages are ignored, so either side can grow.
    pub fn parse(line: &str) -> Option<Message> {
        let line = line.trim_end_matches(['\r', '\n']);
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        match kind {
            "hello" => Some(Message::Hello(one_line(rest))),
            "error" => Some(Message::Error(one_line(rest))),
            "status" => {
                let mut s = Status::default();
                for pair in rest.split_whitespace() {
                    let Some((k, v)) = pair.split_once('=') else { continue };
                    match k {
                        "enabled" => s.enabled = v == "1",
                        "edge" => s.edge = v == "1",
                        "poll_hz" => s.poll_hz = v.parse().ok()?,
                        "output_reports" => s.output_reports = v.parse().ok()?,
                        _ => {}
                    }
                }
                Some(Message::Status(s))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let s = Status {
            enabled: true,
            edge: true,
            poll_hz: 1000,
            output_reports: 12,
        };
        for m in [
            Message::Hello("0.1.0".into()),
            Message::Status(s),
            Message::Error("no Deck controller".into()),
        ] {
            assert_eq!(Message::parse(&m.to_line()), Some(m));
        }
        assert!(s.connected());
        assert!(!Status { poll_hz: 0, ..s }.connected());
    }

    /// Line breaks inside a line must not survive parsing, or they'd turn
    /// into spaces when written back out.
    #[test]
    fn stable_through_a_round_trip() {
        let line = "error error \n\u{1}\0\0\u{7}\n\n\u{1}\0\u{7}";
        let m = Message::parse(line).unwrap();
        assert_eq!(Message::parse(&m.to_line()), Some(m));
        let hello = Message::Hello("0.1\n0".into());
        assert_eq!(hello.to_line(), "hello 0.1 0");
    }

    #[test]
    fn tolerant() {
        // A pty turns \n into \r\n; new keys and kinds are skipped.
        let m = Message::parse("status poll_hz=250 future=thing\r\n").unwrap();
        assert_eq!(m, Message::Status(Status { poll_hz: 250, ..Status::default() }));
        assert_eq!(Message::parse("telemetry x=1"), None);
        assert_eq!(
            Message::parse(&Message::Error("two\nlines".into()).to_line()),
            Some(Message::Error("two lines".into()))
        );
    }
}
