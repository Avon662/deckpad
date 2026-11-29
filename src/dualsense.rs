//! Everything a host needs to believe we're a DualSense (Edge) on USB.
//!
//! Hosts identify a DualSense by VID/PID and then read *raw bytes* at fixed
//! offsets (Linux hid-playstation, SDL, Steam). So the byte layout of
//! report 0x01 and the feature reports matters more than the descriptor.
//! The descriptor below is our own, but it describes the same layout
//! honestly, so generic HID readers (DirectInput, hid-generic) also see a
//! sensible gamepad.

use crate::deck::DeckState;
use std::time::Instant;

pub const VID_SONY: u16 = 0x054C;
pub const PID_DUALSENSE: u16 = 0x0CE6;
pub const PID_DUALSENSE_EDGE: u16 = 0x0DF2;

pub const INPUT_REPORT_LEN: usize = 64;

pub const REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, //       Usage Page (Generic Desktop)
    0x09, 0x05, //       Usage (Game Pad)
    0xA1, 0x01, //       Collection (Application)
    0x85, 0x01, //         Report ID (1)
    0x09, 0x30, //         Usage (X)   left stick X
    0x09, 0x31, //         Usage (Y)   left stick Y
    0x09, 0x32, //         Usage (Z)   right stick X
    0x09, 0x35, //         Usage (Rz)  right stick Y
    0x09, 0x33, //         Usage (Rx)  L2
    0x09, 0x34, //         Usage (Ry)  R2
    0x15, 0x00, //         Logical Minimum (0)
    0x26, 0xFF, 0x00, //   Logical Maximum (255)
    0x75, 0x08, //         Report Size (8)
    0x95, 0x06, //         Report Count (6)
    0x81, 0x02, //         Input (Data,Var,Abs)
    0x06, 0x00, 0xFF, //   Usage Page (Vendor)
    0x09, 0x20, //         Usage (0x20)  sequence counter
    0x95, 0x01, //         Report Count (1)
    0x81, 0x02, //         Input (Data,Var,Abs)
    0x05, 0x01, //         Usage Page (Generic Desktop)
    0x09, 0x39, //         Usage (Hat Switch)
    0x15, 0x00, //         Logical Minimum (0)
    0x25, 0x07, //         Logical Maximum (7)
    0x35, 0x00, //         Physical Minimum (0)
    0x46, 0x3B, 0x01, //   Physical Maximum (315)
    0x65, 0x14, //         Unit (Degrees)
    0x75, 0x04, //         Report Size (4)
    0x95, 0x01, //         Report Count (1)
    0x81, 0x42, //         Input (Data,Var,Abs,Null State)
    0x65, 0x00, //         Unit (None)
    0x45, 0x00, //         Physical Maximum (0)
    0x05, 0x09, //         Usage Page (Button)
    0x19, 0x01, //         Usage Minimum (1)
    0x29, 0x14, //         Usage Maximum (20)
    0x15, 0x00, //         Logical Minimum (0)
    0x25, 0x01, //         Logical Maximum (1)
    0x75, 0x01, //         Report Size (1)
    0x95, 0x14, //         Report Count (20)
    0x81, 0x02, //         Input (Data,Var,Abs)
    0x06, 0x00, 0xFF, //   Usage Page (Vendor)
    0x09, 0x21, //         Usage (0x21)  motion, touch, battery
    0x15, 0x00, //         Logical Minimum (0)
    0x26, 0xFF, 0x00, //   Logical Maximum (255)
    0x75, 0x08, //         Report Size (8)
    0x95, 0x35, //         Report Count (53)
    0x81, 0x02, //         Input (Data,Var,Abs)
    0x85, 0x02, 0x09, 0x22, 0x95, 0x3E, 0x91, 0x02, // Output 0x02: 62 bytes (rumble/LEDs)
    0x85, 0x05, 0x09, 0x33, 0x95, 0x28, 0xB1, 0x02, // Feature 0x05: 40 bytes (calibration)
    0x85, 0x09, 0x09, 0x24, 0x95, 0x13, 0xB1, 0x02, // Feature 0x09: 19 bytes (pairing / MAC)
    0x85, 0x20, 0x09, 0x26, 0x95, 0x3F, 0xB1, 0x02, // Feature 0x20: 63 bytes (firmware info)
    0xC0, //             End Collection
];

/// The 7 bytes of the HID class descriptor after (bLength, bDescriptorType).
pub fn hid_class_descriptor() -> Vec<u8> {
    let len = REPORT_DESCRIPTOR.len() as u16;
    vec![0x11, 0x01, 0x00, 0x01, 0x22, len as u8, (len >> 8) as u8]
}

// ---------- feature reports ----------

/// Deck gyro units: 16 per deg/s. Deck accel: 16384 per g.
/// We pick calibration numbers so hosts convert our raw values with no
/// scaling surprises (see hid-playstation's dualsense_get_calibration_data).
const GYRO_SPEED_DPS: i16 = 2000;
const GYRO_AT_SPEED: i16 = 2000 * 16; // raw value at GYRO_SPEED_DPS
const ACCEL_1G: i16 = 16384;

pub fn feature_calibration() -> Vec<u8> {
    let mut b = vec![0u8; 41];
    b[0] = 0x05;
    let vals: [i16; 17] = [
        0, 0, 0, // pitch/yaw/roll bias
        GYRO_AT_SPEED, -GYRO_AT_SPEED, // pitch plus/minus
        GYRO_AT_SPEED, -GYRO_AT_SPEED, // yaw plus/minus
        GYRO_AT_SPEED, -GYRO_AT_SPEED, // roll plus/minus
        GYRO_SPEED_DPS, GYRO_SPEED_DPS, // speed plus/minus
        ACCEL_1G, -ACCEL_1G, // accel x plus/minus
        ACCEL_1G, -ACCEL_1G, // accel y
        ACCEL_1G, -ACCEL_1G, // accel z
    ];
    for (i, v) in vals.iter().enumerate() {
        b[1 + i * 2..3 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    b
}

pub fn feature_pairing(mac: [u8; 6]) -> Vec<u8> {
    let mut b = vec![0u8; 20];
    b[0] = 0x09;
    // Stored little-endian (reversed), like a real controller.
    for (i, byte) in mac.iter().rev().enumerate() {
        b[1 + i] = *byte;
    }
    b
}

pub fn feature_firmware() -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[0] = 0x20;
    b[1..12].copy_from_slice(b"Nov 28 2026");
    b[12..20].copy_from_slice(b"00:00:00");
    b[24..28].copy_from_slice(&0x0000_0611u32.to_le_bytes()); // hw version
    b[28..32].copy_from_slice(&0x0110_002Au32.to_le_bytes()); // fw version
    b[44..46].copy_from_slice(&0x0630u16.to_le_bytes()); // update version
    b
}

// ---------- input report ----------

/// Raw trigger noise floor (of 32767). Below this the trigger reads 0, so it
/// doesn't flicker at rest.
const TRIGGER_DEADZONE: u32 = 400;

fn stick(v: i16) -> u8 {
    ((v as i32 + 32768) >> 8) as u8
}

fn stick_inv(v: i16) -> u8 {
    (((-(v as i32)).clamp(-32768, 32767) + 32768) >> 8) as u8
}

fn trigger(v: u16) -> u8 {
    let v = (v as u32).min(32767);
    if v <= TRIGGER_DEADZONE {
        0
    } else {
        ((v - TRIGGER_DEADZONE) * 255 / (32767 - TRIGGER_DEADZONE)) as u8
    }
}

fn hat(up: bool, down: bool, left: bool, right: bool) -> u8 {
    let v = (up && !down, down && !up);
    let h = (left && !right, right && !left);
    match (v, h) {
        ((true, _), (_, true)) => 1,
        ((true, _), (true, _)) => 7,
        ((true, _), _) => 0,
        ((_, true), (_, true)) => 3,
        ((_, true), (true, _)) => 5,
        ((_, true), _) => 4,
        (_, (_, true)) => 2,
        (_, (true, _)) => 6,
        _ => 8,
    }
}

fn neg(v: i16) -> i16 {
    v.checked_neg().unwrap_or(i16::MAX)
}

/// Deck IMU axes -> DualSense IMU axes.
///
/// Both kernel drivers (hid-steam, hid-playstation) expose motion in the
/// same evdev convention, so this follows hid-steam's remapping. If gyro
/// turns the wrong way on your PC, flip the sign in here and only here.
fn motion(s: &DeckState) -> ([i16; 3], [i16; 3]) {
    let [ax, ay, az] = s.accel;
    let [gx, gy, gz] = s.gyro;
    ([gx, gz, neg(gy)], [ax, az, neg(ay)])
}

/// DualSense touchpad is 1920x1080. Left trackpad drives the left half,
/// right trackpad the right half, so games see two-finger touch.
const TOUCH_W_HALF: u32 = 960;
const TOUCH_H: u32 = 1080;

fn pad_to_touch(x: i16, y: i16, right_half: bool) -> (u16, u16) {
    let x01 = (x as i32 + 32768) as u32;
    let y01 = (32767 - y as i32) as u32; // flip: touchpad y grows downward
    let mut tx = x01 * (TOUCH_W_HALF - 1) / 65535;
    if right_half {
        tx += TOUCH_W_HALF;
    }
    (tx as u16, (y01 * (TOUCH_H - 1) / 65535) as u16)
}

fn touch_point(active: bool, id: u8, x: u16, y: u16) -> [u8; 4] {
    [
        if active { id & 0x7F } else { 0x80 | (id & 0x7F) },
        x as u8,
        ((x >> 8) as u8 & 0x0F) | (((y & 0x0F) as u8) << 4),
        (y >> 4) as u8,
    ]
}

/// Turns Deck snapshots into DualSense USB input reports.
pub struct Translator {
    start: Instant,
    seq: u8,
    touch_ids: [u8; 2],
    touching: [bool; 2],
    next_touch_id: u8,
    /// DualSense status byte: low nibble 0..10 capacity, high nibble
    /// 0 = discharging, 1 = charging, 2 = full.
    pub battery_status: u8,
}

impl Default for Translator {
    fn default() -> Self {
        Self::new()
    }
}

impl Translator {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            seq: 0,
            touch_ids: [0; 2],
            touching: [false; 2],
            next_touch_id: 0,
            battery_status: 0x08,
        }
    }

    fn touch_id(&mut self, idx: usize, active: bool) -> u8 {
        if active && !self.touching[idx] {
            self.touch_ids[idx] = self.next_touch_id;
            self.next_touch_id = (self.next_touch_id + 1) & 0x7F;
        }
        self.touching[idx] = active;
        self.touch_ids[idx]
    }

    pub fn report(&mut self, s: &DeckState) -> [u8; INPUT_REPORT_LEN] {
        let b = &s.buttons;
        let mut r = [0u8; INPUT_REPORT_LEN];
        r[0] = 0x01;
        r[1] = stick(s.lx);
        r[2] = stick_inv(s.ly);
        r[3] = stick(s.rx);
        r[4] = stick_inv(s.ry);
        let (l2, r2) = (trigger(s.lt), trigger(s.rt));
        r[5] = l2;
        r[6] = r2;
        r[7] = self.seq;
        self.seq = self.seq.wrapping_add(1);

        // Xbox-style positions -> PlayStation: A=cross B=circle X=square Y=triangle
        r[8] = hat(b.up, b.down, b.left, b.right)
            | (b.x as u8) << 4
            | (b.a as u8) << 5
            | (b.b as u8) << 6
            | (b.y as u8) << 7;
        r[9] = (b.l1 as u8)
            | (b.r1 as u8) << 1
            | ((l2 > 0) as u8) << 2
            | ((r2 > 0) as u8) << 3
            | (b.view as u8) << 4 // Create
            | (b.menu as u8) << 5 // Options
            | (b.l3 as u8) << 6
            | (b.r3 as u8) << 7;
        r[10] = (b.steam as u8) // PS
            | ((b.lpad_click || b.rpad_click) as u8) << 1 // touchpad click
            | (b.qam as u8) << 2 // mic
            | (b.l4 as u8) << 4 // Edge left Fn
            | (b.r4 as u8) << 5 // Edge right Fn
            | (b.l5 as u8) << 6 // Edge left paddle
            | (b.r5 as u8) << 7; // Edge right paddle

        let (gyro, accel) = motion(s);
        for i in 0..3 {
            r[16 + i * 2..18 + i * 2].copy_from_slice(&gyro[i].to_le_bytes());
            r[22 + i * 2..24 + i * 2].copy_from_slice(&accel[i].to_le_bytes());
        }
        // Sensor timestamp ticks are 1/3 microsecond.
        let ts = (self.start.elapsed().as_micros() as u64).wrapping_mul(3) as u32;
        r[28..32].copy_from_slice(&ts.to_le_bytes());

        let lid = self.touch_id(0, b.lpad_touch);
        let (lx, ly) = pad_to_touch(s.lpad_x, s.lpad_y, false);
        r[33..37].copy_from_slice(&touch_point(b.lpad_touch, lid, lx, ly));
        let rid = self.touch_id(1, b.rpad_touch);
        let (rx, ry) = pad_to_touch(s.rpad_x, s.rpad_y, true);
        r[37..41].copy_from_slice(&touch_point(b.rpad_touch, rid, rx, ry));

        r[53] = self.battery_status;
        r
    }
}

/// The reply to a device-to-host control request from the PC, cut to the
/// `length` it asked for, or `None` to stall (unsupported). `input` is the
/// latest input report, for GET_REPORT on it.
pub fn control_in(
    request_type: u8,
    request: u8,
    value: u16,
    length: u16,
    input: &[u8; INPUT_REPORT_LEN],
    mac: [u8; 6],
) -> Option<Vec<u8>> {
    let mut reply = match (request_type, request) {
        // GET_DESCRIPTOR (interface)
        (0x81, 0x06) => match value >> 8 {
            0x22 => REPORT_DESCRIPTOR.to_vec(),
            0x21 => {
                let mut d = vec![9, 0x21];
                d.extend(hid_class_descriptor());
                d
            }
            _ => return None,
        },
        // GET_REPORT
        (0xA1, 0x01) => match ((value >> 8) as u8, value as u8) {
            (3, 0x05) => feature_calibration(),
            (3, 0x09) => feature_pairing(mac),
            (3, 0x20) => feature_firmware(),
            (1, 0x01) => input.to_vec(),
            _ => return None,
        },
        (0xA1, 0x02) => vec![0], // GET_IDLE
        (0xA1, 0x03) => vec![1], // GET_PROTOCOL: report
        _ => return None,
    };
    reply.truncate(length as usize);
    Some(reply)
}

/// The rumble a PC asks for in output report 0x02: (strong, weak), the
/// low-frequency left motor and the high-frequency right one, 0-255 each.
/// `None` when the report doesn't set the motors (an LED-only update, say).
///
/// Layout as Linux's hid-playstation and SDL write it: byte 1 is
/// valid_flag0, whose bits 0x01 (compatible vibration) and 0x02 (haptics
/// select) mean "the motor bytes count"; byte 3 is the right motor, byte 4
/// the left.
pub fn rumble(report: &[u8]) -> Option<(u8, u8)> {
    if report.len() < 5 || report[0] != 0x02 || report[1] & 0x03 == 0 {
        return None;
    }
    Some((report[4], report[3]))
}

/// Battery status nibble pair from the Deck's own battery.
pub fn read_battery_status() -> Option<u8> {
    let base = std::path::Path::new("/sys/class/power_supply/BAT1");
    let cap: u32 = std::fs::read_to_string(base.join("capacity")).ok()?.trim().parse().ok()?;
    let status = std::fs::read_to_string(base.join("status")).unwrap_or_default();
    let charge = match status.trim() {
        "Charging" => 1,
        "Full" => 2,
        _ => 0,
    };
    Some((charge << 4) | (cap / 10).min(10) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rumble_from_output_reports() {
        let mut r = [0u8; 48];
        r[0] = 0x02;
        r[1] = 0x03;
        r[3] = 40; // right, weak
        r[4] = 200; // left, strong
        assert_eq!(rumble(&r), Some((200, 40)));
        r[1] = 0x04; // lightbar only: motors untouched
        assert_eq!(rumble(&r), None);
        assert_eq!(rumble(&[0x05, 0x03, 0, 1, 2]), None);
    }
    use crate::deck::{Buttons, DeckState};

    /// Tiny HID descriptor walker: total bits per (report id, main item kind).
    fn report_bits(desc: &[u8]) -> std::collections::BTreeMap<(u8, u8), u32> {
        let mut out = std::collections::BTreeMap::new();
        let (mut size, mut count, mut id) = (0u32, 0u32, 0u8);
        let mut i = 0;
        while i < desc.len() {
            let prefix = desc[i];
            let n = match prefix & 0x03 { 3 => 4, x => x as usize };
            let data = desc[i + 1..i + 1 + n].iter().rev().fold(0u32, |a, b| a << 8 | *b as u32);
            match prefix & 0xFC {
                0x74 => size = data,
                0x94 => count = data,
                0x84 => id = data as u8,
                0x80 | 0x90 | 0xB0 => *out.entry((id, prefix & 0xFC)).or_default() += size * count,
                _ => {}
            }
            i += 1 + n;
        }
        out
    }

    #[test]
    fn descriptor_sizes_match_real_dualsense() {
        let bits = report_bits(REPORT_DESCRIPTOR);
        assert_eq!(bits[&(0x01, 0x80)], 63 * 8, "input 0x01");
        assert_eq!(bits[&(0x02, 0x90)], 62 * 8, "output 0x02");
        assert_eq!(bits[&(0x05, 0xB0)], 40 * 8, "feature 0x05");
        assert_eq!(bits[&(0x09, 0xB0)], 19 * 8, "feature 0x09");
        assert_eq!(bits[&(0x20, 0xB0)], 63 * 8, "feature 0x20");
    }

    #[test]
    fn feature_sizes() {
        assert_eq!(feature_calibration().len(), 41);
        assert_eq!(feature_pairing([1, 2, 3, 4, 5, 6]).len(), 20);
        assert_eq!(feature_firmware().len(), 64);
    }

    /// Reproduces hid-playstation's calibration math to prove raw Deck
    /// units come out as real-world units on the host.
    #[test]
    fn calibration_is_identity_for_deck_units() {
        let c = feature_calibration();
        let g = |o: usize| i16::from_le_bytes([c[o], c[o + 1]]) as i64;
        let speed_2x = g(19) + g(21);
        let denom = (g(7) - g(1)).abs() + (g(9) - g(1)).abs();
        let raw = 16 * 90; // 90 deg/s on the Deck
        let out = raw * speed_2x * 1024 / denom; // host units: 1024 per deg/s
        assert_eq!(out, 90 * 1024);

        let range_2g = g(23) - g(25);
        let bias = g(23) - range_2g / 2;
        let raw = 16384; // 1 g on the Deck
        let out = (raw - bias) * 2 * 8192 / range_2g; // host units: 8192 per g
        assert_eq!(out, 8192);
    }

    #[test]
    fn neutral_state_is_neutral() {
        let mut t = Translator::new();
        let r = t.report(&DeckState::default());
        assert_eq!(&r[1..7], &[128, 128, 128, 128, 0, 0]);
        assert_eq!(r[8] & 0x0F, 8, "hat neutral");
        assert_eq!(r[9] & 0x0C, 0, "no digital L2/R2");
        assert_eq!(r[33] & 0x80, 0x80, "no touch");
    }

    #[test]
    fn trigger_noise_is_zero_and_full_is_full() {
        assert_eq!(trigger(0), 0);
        assert_eq!(trigger(399), 0);
        assert_eq!(trigger(32767), 255);
        assert!(trigger(16000) > 110 && trigger(16000) < 130);
    }

    #[test]
    fn stick_extremes() {
        assert_eq!(stick(-32768), 0);
        assert_eq!(stick(32767), 255);
        assert_eq!(stick_inv(32767), 0, "deck up -> DS top");
        assert_eq!(stick_inv(-32768), 255);
    }

    #[test]
    fn hat_directions() {
        assert_eq!(hat(true, false, false, false), 0);
        assert_eq!(hat(true, false, false, true), 1);
        assert_eq!(hat(false, true, true, false), 5);
        assert_eq!(hat(true, true, false, false), 8);
    }

    #[test]
    fn back_buttons_land_on_edge_bits() {
        let mut t = Translator::new();
        let s = DeckState {
            buttons: Buttons { l4: true, r5: true, ..Default::default() },
            ..Default::default()
        };
        let r = t.report(&s);
        assert_eq!(r[10], 0b1001_0000);
    }

    #[test]
    fn touch_encoding_roundtrip() {
        let p = touch_point(true, 5, 1919, 1079);
        let x = p[1] as u16 | ((p[2] & 0x0F) as u16) << 8;
        let y = (p[2] >> 4) as u16 | (p[3] as u16) << 4;
        assert_eq!((p[0], x, y), (5, 1919, 1079));
    }
}
