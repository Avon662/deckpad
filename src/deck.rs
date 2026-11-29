//! Reading the Steam Deck's built-in controller straight from hidraw.
//!
//! The Deck controller (VID 28DE, PID 1205) sends a 64-byte "deck state"
//! report (type 0x09) about every 4 ms. The layout below follows the Linux
//! kernel's hid-steam driver. Multiple processes can read the same hidraw
//! node, so Steam keeps working while we read alongside it.
//!
//! One catch: in Gaming Mode Steam switches the motion sensors off whenever
//! the game in front doesn't use them, and Deckpad is that game. Then
//! gyro and accelerometer read exactly zero. `Controller` notices and turns
//! them back on, the same way Linux's hid-steam driver does.

use anyhow::{bail, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::fd::AsRawFd,
    path::PathBuf,
    time::{Duration, Instant},
};

const HID_ID: &str = "HID_ID=0003:000028DE:00001205";
const DECK_STATE: u8 = 0x09;

/// One decoded snapshot of the Deck's controls.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DeckState {
    pub buttons: Buttons,
    /// Sticks, -32768..=32767. Y is positive = up (Deck convention).
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    /// Raw triggers, 0..=32767.
    pub lt: u16,
    pub rt: u16,
    /// Trackpads, -32768..=32767. Y is positive = up.
    pub lpad_x: i16,
    pub lpad_y: i16,
    pub rpad_x: i16,
    pub rpad_y: i16,
    /// Accelerometer (16384 = 1 g) and gyro (16 = 1 deg/s), Deck axes.
    pub accel: [i16; 3],
    pub gyro: [i16; 3],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Buttons {
    pub a: bool,
    pub b: bool,
    pub x: bool,
    pub y: bool,
    pub l1: bool,
    pub r1: bool,
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub view: bool,
    pub menu: bool,
    pub steam: bool,
    pub qam: bool,
    pub l3: bool,
    pub r3: bool,
    pub l4: bool,
    pub r4: bool,
    pub l5: bool,
    pub r5: bool,
    pub lpad_click: bool,
    pub rpad_click: bool,
    pub lpad_touch: bool,
    pub rpad_touch: bool,
}

fn i16_at(d: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([d[off], d[off + 1]])
}

fn u16_at(d: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([d[off], d[off + 1]])
}

fn bit(byte: u8, n: u8) -> bool {
    byte & (1 << n) != 0
}

/// Parse one raw hidraw report. Returns `None` for anything that isn't a
/// deck-state report (the controller sends a few other report types too).
pub fn parse(d: &[u8]) -> Option<DeckState> {
    if d.len() < 60 || d[0] != 0x01 || d[2] != DECK_STATE {
        return None;
    }
    let (b8, b9, b10, b11, b13, b14) = (d[8], d[9], d[10], d[11], d[13], d[14]);
    let buttons = Buttons {
        r1: bit(b8, 2),
        l1: bit(b8, 3),
        y: bit(b8, 4),
        b: bit(b8, 5),
        x: bit(b8, 6),
        a: bit(b8, 7),
        up: bit(b9, 0),
        right: bit(b9, 1),
        left: bit(b9, 2),
        down: bit(b9, 3),
        view: bit(b9, 4),
        steam: bit(b9, 5),
        menu: bit(b9, 6),
        l5: bit(b9, 7),
        r5: bit(b10, 0),
        lpad_click: bit(b10, 1),
        rpad_click: bit(b10, 2),
        lpad_touch: bit(b10, 3),
        rpad_touch: bit(b10, 4),
        l3: bit(b10, 6),
        r3: bit(b11, 2),
        l4: bit(b13, 1),
        r4: bit(b13, 2),
        qam: bit(b14, 2),
    };
    Some(DeckState {
        buttons,
        lpad_x: i16_at(d, 16),
        lpad_y: i16_at(d, 18),
        rpad_x: i16_at(d, 20),
        rpad_y: i16_at(d, 22),
        accel: [i16_at(d, 24), i16_at(d, 26), i16_at(d, 28)],
        gyro: [i16_at(d, 30), i16_at(d, 32), i16_at(d, 34)],
        lt: u16_at(d, 44),
        rt: u16_at(d, 46),
        lx: i16_at(d, 48),
        ly: i16_at(d, 50),
        rx: i16_at(d, 52),
        ry: i16_at(d, 54),
    })
}

/// Find the hidraw node for the Deck's controller interface.
///
/// The controller exposes three hidraw nodes (keyboard, mouse, controller).
/// We want USB interface 2. If the sysfs path doesn't tell us, we fall back
/// to the first node that actually produces deck-state reports.
pub fn find_hidraw() -> Result<PathBuf> {
    let mut candidates = Vec::new();
    for entry in fs::read_dir("/sys/class/hidraw").context("no /sys/class/hidraw")? {
        let entry = entry?;
        let uevent = fs::read_to_string(entry.path().join("device/uevent")).unwrap_or_default();
        if !uevent.contains(HID_ID) {
            continue;
        }
        let real = fs::canonicalize(entry.path().join("device")).unwrap_or_default();
        let is_intf2 = real.to_string_lossy().contains(":1.2/");
        let dev = PathBuf::from("/dev").join(entry.file_name());
        candidates.push((is_intf2, dev));
    }
    candidates.sort_by_key(|(intf2, _)| !*intf2);
    if let Some((true, dev)) = candidates.first() {
        return Ok(dev.clone());
    }
    for (_, dev) in &candidates {
        if probe(dev) {
            return Ok(dev.clone());
        }
    }
    bail!("Steam Deck controller not found (is this running on a Steam Deck?)")
}

/// The Deck's controller, read report by report, keeping its motion sensors
/// on.
pub struct Controller {
    file: File,
    pub path: PathBuf,
    writable: bool,
    imu_asked: Option<Instant>,
}

/// Steam controller protocol: ID_SET_SETTINGS_VALUES with one setting,
/// SETTING_IMU_MODE = SEND_RAW_ACCEL | SEND_RAW_GYRO.
const IMU_ON: [u8; 6] = [0x00, 0x87, 0x03, 0x30, 0x18, 0x00];
/// Don't ask more often than this while the sensors are off.
const IMU_RETRY: Duration = Duration::from_millis(50);

impl Controller {
    pub fn open() -> Result<Controller> {
        let path = find_hidraw()?;
        // Writing is only for the sensor setting; reading alone still works.
        let (file, writable) = match OpenOptions::new().read(true).write(true).open(&path) {
            Ok(f) => (f, true),
            Err(_) => (File::open(&path).with_context(|| format!("open {}", path.display()))?, false),
        };
        Ok(Controller {
            file,
            path,
            writable,
            imu_asked: None,
        })
    }

    /// Blocks for the next report: its state, or `None` for reports that
    /// aren't controller state.
    pub fn read(&mut self) -> io::Result<Option<DeckState>> {
        let mut buf = [0u8; 64];
        let n = self.file.read(&mut buf)?;
        let state = parse(&buf[..n]);
        if let Some(s) = &state {
            // With the sensors on, gravity alone keeps the accelerometer off
            // zero, so all zeros means they're off.
            if s.accel == [0; 3] && s.gyro == [0; 3] {
                self.imu_on();
            }
        }
        Ok(state)
    }

    fn imu_on(&mut self) {
        if !self.writable || self.imu_asked.is_some_and(|t| t.elapsed() < IMU_RETRY) {
            return;
        }
        self.imu_asked = Some(Instant::now());
        if send_feature(&self.file, &IMU_ON).is_err() {
            // Not ours to fix (e.g. no write access); stop trying.
            self.writable = false;
        }
    }
}

/// Sends a Steam controller command as a feature report: report id 0, the
/// command, zero padded to the controller's 64 bytes.
fn send_feature(file: &File, command: &[u8]) -> io::Result<()> {
    let mut report = [0u8; 65];
    report[..command.len()].copy_from_slice(command);
    // HIDIOCSFEATURE(len): _IOC(read|write, 'H', 0x06, len).
    let request = (3 << 30) | ((report.len() as u64) << 16) | ((b'H' as u64) << 8) | 0x06;
    // SAFETY: a valid fd and a buffer of exactly the length encoded in the
    // request.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), request as _, report.as_ptr()) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The Deck's rumble motors. Needs write access to the controller's hidraw
/// node (root, or the `deck` user's seat ACL).
pub struct Haptics {
    file: File,
    current: (u8, u8),
}

impl Haptics {
    pub fn open() -> Result<Haptics> {
        let path = find_hidraw()?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("open {} for writing", path.display()))?;
        Ok(Haptics { file, current: (0, 0) })
    }

    /// Runs the motors at `strong` (left, low frequency) and `weak` (right,
    /// high frequency), 0-255, until told otherwise. Repeats are skipped.
    pub fn rumble(&mut self, strong: u8, weak: u8) -> io::Result<()> {
        if (strong, weak) == self.current {
            return Ok(());
        }
        // ID_TRIGGER_RUMBLE_CMD, as Linux's hid-steam sends it: intensity 0,
        // left and right speeds (16 bit), left and right gain.
        let [ls_lo, ls_hi] = ((strong as u16) << 8).to_le_bytes();
        let [rs_lo, rs_hi] = ((weak as u16) << 8).to_le_bytes();
        send_feature(&self.file, &[0x00, 0xEB, 0x07, 0x00, 0, 0, ls_lo, ls_hi, rs_lo, rs_hi, 2, 0])?;
        self.current = (strong, weak);
        Ok(())
    }

    pub fn running(&self) -> bool {
        self.current != (0, 0)
    }
}

/// Stops the motors without a `Haptics`, for when the one in use can't be
/// reached (its owner is stuck).
pub fn stop_motors() -> Result<()> {
    let path = find_hidraw()?;
    let file = OpenOptions::new().write(true).open(&path)?;
    send_feature(&file, &[0x00, 0xEB, 0x07, 0x00, 0, 0, 0, 0, 0, 0, 2, 0])?;
    Ok(())
}

/// The motors run until told to stop, so stop them whenever this goes away,
/// a panic included.
impl Drop for Haptics {
    fn drop(&mut self) {
        if self.running() {
            let _ = self.rumble(0, 0);
        }
    }
}

fn probe(dev: &PathBuf) -> bool {
    // Deck-state reports arrive every few ms, so a handful of reads is plenty.
    let Ok(mut f) = File::open(dev) else { return false };
    let mut buf = [0u8; 64];
    (0..8).any(|_| matches!(f.read(&mut buf), Ok(n) if parse(&buf[..n]).is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_offsets() {
        let mut d = [0u8; 64];
        d[0] = 0x01;
        d[2] = 0x09;
        d[3] = 0x40;
        d[8] = 0b1000_0000; // A
        d[13] = 0b0000_0010; // L4
        d[44..46].copy_from_slice(&1234u16.to_le_bytes());
        d[48..50].copy_from_slice(&(-32768i16).to_le_bytes());
        d[54..56].copy_from_slice(&32767i16.to_le_bytes());
        let s = parse(&d).unwrap();
        assert!(s.buttons.a && s.buttons.l4 && !s.buttons.b);
        assert_eq!(s.lt, 1234);
        assert_eq!(s.lx, -32768);
        assert_eq!(s.ry, 32767);
    }

    #[test]
    fn ignores_other_reports() {
        let mut d = [0u8; 64];
        d[0] = 0x01;
        d[2] = 0x04;
        assert!(parse(&d).is_none());
    }
}
