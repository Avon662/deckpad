//! Being the controller: everything that needs root.
//!
//! Threads:
//!   reader  - reads the Deck controller's hidraw node, keeps the latest state
//!   sender  - turns the latest state into a DualSense report and sends it
//!             every time the host polls (1 ms), so nothing is ever dropped
//!   output  - takes the host's output reports: rumble drives the Deck's
//!             motors (LEDs and adaptive triggers have nothing to drive)
//!   control - answers USB control requests (descriptors, feature reports)
//!   status  - reports connection state and poll rate to the caller
//!
//! However it ends (stop, error or panic), the motors stop, the gadget is
//! removed and the port goes back to host mode: those live in values whose
//! `Drop` does it, so a panic unwinding through `run` cleans up too. A
//! thread that ends for any reason sets `stop`, so the rest follow it out.
//! And if stopping ever stalls (a thread stuck in the kernel), a watchdog
//! does the cleanup itself after `STOP_GRACE` and exits: `serve` runs as
//! root, so nothing else could stop it or give the port back.

use crate::deck::{self, DeckState};
use crate::dualsense as ds;
use crate::status::{self, Status};
use crate::{lock, usb};
use anyhow::{Context, Result};
use bytes::{Bytes, BytesMut};
use log::{debug, info, warn};
use std::{
    io::ErrorKind,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use usb_gadget::{
    default_udc,
    function::custom::{
        Custom, CustomBuilder, CustomDesc, Endpoint, EndpointDirection, EndpointReceiver, EndpointSender, Event,
        Interface, TransferType,
    },
    Class, Config, Gadget, Id, Strings,
};

fn machine_id() -> [u8; 16] {
    let text = std::fs::read_to_string("/etc/machine-id").unwrap_or_default();
    let mut out = [0x42u8; 16];
    for (i, chunk) in text.trim().as_bytes().chunks(2).take(16).enumerate() {
        if let Ok(b) = u8::from_str_radix(std::str::from_utf8(chunk).unwrap_or("42"), 16) {
            out[i] = b;
        }
    }
    out
}

/// How long a blocked wait (a USB event, a host poll) lasts before checking
/// `stop` again; it bounds how long stopping takes.
const TICK: Duration = Duration::from_millis(50);

/// How long stopping may take before the watchdog takes over. Well inside
/// the window's own wait on quit.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Sets its flag when dropped: at the end of a thread, or while a panic
/// unwinds it.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A worker thread's end: sets `stop` so the others follow, and notes which
/// ones are done, so a stalled stop can say which one it's waiting for.
struct ThreadEnd<'a> {
    name: &'static str,
    stop: &'a AtomicBool,
    running: &'a Mutex<Vec<&'static str>>,
}

impl<'a> ThreadEnd<'a> {
    fn new(name: &'static str, stop: &'a AtomicBool, running: &'a Mutex<Vec<&'static str>>) -> Self {
        lock(running).push(name);
        ThreadEnd { name, stop, running }
    }
}

impl Drop for ThreadEnd<'_> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        lock(self.running).retain(|n| *n != self.name);
        if thread::panicking() {
            warn!("{} thread panicked", self.name);
        }
    }
}

/// Where stopping is, for the watchdog's report.
const PHASES: [&str; 4] = ["serving", "waiting for threads", "removing the gadget", "restoring host mode"];

/// Waits for `stop`, then gives the rest of `run` `STOP_GRACE` to finish. If
/// it doesn't, cleans up directly and exits the process.
fn watchdog(
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    phase: Arc<std::sync::atomic::AtomicUsize>,
    running: Arc<Mutex<Vec<&'static str>>>,
    switched: bool,
) {
    while !stop.load(Ordering::Relaxed) && !done.load(Ordering::Relaxed) {
        thread::sleep(TICK);
    }
    let deadline = Instant::now() + STOP_GRACE;
    while Instant::now() < deadline {
        if done.load(Ordering::Relaxed) {
            return;
        }
        thread::sleep(TICK);
    }
    let phase = PHASES.get(phase.load(Ordering::Relaxed)).copied().unwrap_or("?");
    // try_lock: whatever is stuck might hold it.
    let waiting = running.try_lock().map(|r| r.join(", ")).unwrap_or_else(|_| "?".into());
    warn!(
        "stopping stalled for {} s while {phase} (threads still running: {waiting}); cleaning up directly",
        STOP_GRACE.as_secs()
    );
    if let Err(e) = deck::stop_motors() {
        debug!("stopping motors: {e:#}");
    }
    if let Err(e) = usb_gadget::remove_all() {
        warn!("removing gadgets: {e}");
    }
    if switched {
        usb::restore_host_mode();
    }
    warn!("cleaned up; exiting");
    std::process::exit(1);
}

/// Ends any other `deckpad serve` still running: there should only ever be
/// one, and one left over (stuck, from an older version) would hold the USB
/// port. Asks politely first, then insists.
fn stop_other_instances() {
    let me = std::process::id();
    let others = || -> Vec<i32> {
        let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
        dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|&pid| pid != me)
            .filter(|pid| {
                let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) else { return false };
                let mut args = cmd.split(|b| *b == 0);
                let exe = args.next().unwrap_or_default();
                exe.ends_with(b"/deckpad") && args.next() == Some(b"serve")
            })
            .map(|pid| pid as i32)
            .collect()
    };
    let found = others();
    if found.is_empty() {
        return;
    }
    warn!("stopping {} leftover deckpad serve process(es): {found:?}", found.len());
    for &pid in &found {
        // SAFETY: plain kill(2) on a pid we just found.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && !others().is_empty() {
        thread::sleep(TICK);
    }
    for pid in others() {
        warn!("killing stuck deckpad serve {pid}");
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Reads the controller for as long as the process lives (a read blocks, so
/// it isn't joined). `dead` is set if it ever ends: a panic.
fn reader_loop(state: Arc<Mutex<DeckState>>, dead: Arc<AtomicBool>) {
    let _dead = SetOnDrop(&dead);
    loop {
        let mut c = match deck::Controller::open() {
            Ok(c) => c,
            Err(e) => {
                warn!("{e:#}; retrying");
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        info!("reading Deck controller from {}", c.path.display());
        while let Ok(read) = c.read() {
            if let Some(s) = read {
                *lock(&state) = s;
            }
        }
        warn!("lost the Deck controller, reconnecting");
    }
}

/// The Deck's rumble motors, shared by the threads that hear from the PC.
#[derive(Default)]
struct Motors(Mutex<Option<deck::Haptics>>);

impl Motors {
    /// Applies an output report's rumble, if it has any.
    fn apply(&self, report: &[u8]) {
        if let Some((strong, weak)) = ds::rumble(report) {
            self.set(strong, weak);
        }
    }

    fn set(&self, strong: u8, weak: u8) {
        if let Some(h) = lock(&self.0).as_mut()
            && let Err(e) = h.rumble(strong, weak) {
                debug!("rumble: {e}");
            }
    }

    fn running(&self) -> bool {
        lock(&self.0).as_ref().is_some_and(deck::Haptics::running)
    }

    fn stop(&self) {
        self.set(0, 0);
    }
}

/// Counters the status thread publishes, and the motors.
#[derive(Default)]
struct Stats {
    motors: Motors,
    /// The PC configured us (USB "enable"), cleared on "disable".
    enabled: AtomicBool,
    /// Input reports the PC has taken.
    sent: AtomicU64,
    output_reports: AtomicU64,
}

fn sender_loop(
    mut ep: EndpointSender,
    state: Arc<Mutex<DeckState>>,
    latest: Arc<Mutex<[u8; ds::INPUT_REPORT_LEN]>>,
    stats: &Stats,
    stop: &AtomicBool,
) {
    let mut t = ds::Translator::new();
    let mut battery_checked = Instant::now() - Duration::from_secs(60);
    while !stop.load(Ordering::Relaxed) {
        if battery_checked.elapsed() > Duration::from_secs(5) {
            if let Some(b) = ds::read_battery_status() {
                t.battery_status = b;
            }
            battery_checked = Instant::now();
        }
        let snapshot = *lock(&state);
        let report = t.report(&snapshot);
        *lock(&latest) = report;
        // Until the PC enables us, the kernel holds a send in io_submit
        // itself, past any timeout and deaf to `stop`. So only send while
        // enabled (the control thread tracks it).
        if !stats.enabled.load(Ordering::Relaxed) {
            thread::sleep(TICK);
            continue;
        }
        // Queue length is 1, so this blocks until the host polls: we always
        // send the freshest state and never drop or pile up reports.
        match ep.send_timeout(Bytes::copy_from_slice(&report), TICK) {
            Ok(()) => {
                stats.sent.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) if e.kind() == ErrorKind::TimedOut => {}
            Err(e) => {
                debug!("send: {e}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn output_loop(mut ep: EndpointReceiver, stats: &Stats, stop: &AtomicBool) {
    let mut logged = false;
    while !stop.load(Ordering::Relaxed) {
        // As in sender_loop: a receive queued before the PC enables us
        // blocks in the kernel.
        if !stats.enabled.load(Ordering::Relaxed) {
            thread::sleep(TICK);
            continue;
        }
        match ep.recv_timeout(BytesMut::with_capacity(64), TICK) {
            Ok(Some(data)) => {
                stats.output_reports.fetch_add(1, Ordering::Relaxed);
                if !logged {
                    info!("the PC sent its first output report ({} bytes)", data.len());
                    logged = true;
                }
                stats.motors.apply(&data);
            }
            Ok(None) => {}
            Err(e) if e.kind() == ErrorKind::TimedOut => {}
            Err(e) => {
                debug!("recv: {e}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn control_loop(
    custom: &mut Custom,
    latest: &Mutex<[u8; ds::INPUT_REPORT_LEN]>,
    mac: [u8; 6],
    stats: &Stats,
    stop: &AtomicBool,
) -> Result<()> {
    while !stop.load(Ordering::Relaxed) {
        let Some(event) = custom.event_timeout(TICK)? else { continue };
        match event {
            Event::SetupDeviceToHost(req) => {
                let c = req.ctrl_req();
                let (rtype, request, value, length) = (c.request_type, c.request, c.value, c.length);
                let input = *lock(latest);
                match ds::control_in(rtype, request, value, length, &input, mac) {
                    Some(data) => {
                        debug!("ctrl in {rtype:02x}/{request:02x} value={value:04x} -> {} bytes", data.len());
                        req.send(&data)?;
                    }
                    None => {
                        debug!("ctrl in {rtype:02x}/{request:02x} value={value:04x} unsupported, stalling");
                        req.halt()?;
                    }
                }
            }
            Event::SetupHostToDevice(req) => {
                let c = req.ctrl_req();
                let (rtype, request, value) = (c.request_type, c.request, c.value);
                let data = req.recv_all()?;
                debug!("ctrl out {rtype:02x}/{request:02x} value={value:04x} ({} bytes)", data.len());
                // SET_REPORT (output): some hosts send rumble this way.
                if (rtype, request) == (0x21, 0x09) && value >> 8 == 2 {
                    stats.output_reports.fetch_add(1, Ordering::Relaxed);
                    stats.motors.apply(&data);
                }
            }
            Event::Enable => {
                info!("connected: the PC sees a DualSense now");
                stats.enabled.store(true, Ordering::Relaxed);
            }
            Event::Disable => {
                info!("disconnected from the PC");
                stats.enabled.store(false, Ordering::Relaxed);
                stats.motors.stop();
            }
            other => debug!("usb event {other:?}"),
        }
    }
    Ok(())
}

/// Reports the status every `status::INTERVAL` until `stop`. The poll rate
/// is measured over the last second.
fn status_loop(
    stats: &Stats,
    edge: bool,
    reader_dead: &AtomicBool,
    stop: &AtomicBool,
    report: &(dyn Fn(Status) + Sync),
) {
    let mut window = std::collections::VecDeque::new();
    while !stop.load(Ordering::Relaxed) {
        if reader_dead.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        window.push_back((now, stats.sent.load(Ordering::Relaxed)));
        while window.len() > 1 && now - window[0].0 > Duration::from_secs(1) {
            window.pop_front();
        }
        let (t0, n0) = window[0];
        let span = (now - t0).as_secs_f64();
        let poll_hz = if span > 0.1 {
            ((window[window.len() - 1].1 - n0) as f64 / span).round() as u32
        } else {
            0
        };
        // Unplugged mid-rumble: the PC can't send the stop, so we do.
        if poll_hz == 0 && span > 0.5 && stats.motors.running() {
            stats.motors.stop();
        }
        report(Status {
            enabled: stats.enabled.load(Ordering::Relaxed),
            edge,
            poll_hz,
            output_reports: stats.output_reports.load(Ordering::Relaxed),
        });
        let next = Instant::now() + status::INTERVAL;
        while Instant::now() < next && !stop.load(Ordering::Relaxed) {
            thread::sleep(TICK);
        }
    }
}

/// Puts the port back in host mode when dropped, if it was ours to switch.
/// Declared before the gadget in `run`, so it drops after the gadget is
/// removed.
struct Port {
    switched: bool,
}

impl Drop for Port {
    fn drop(&mut self) {
        if self.switched {
            let t = Instant::now();
            usb::restore_host_mode();
            info!("port back in host mode ({} ms)", t.elapsed().as_millis());
        }
    }
}

/// Prints decoded controller state whenever it changes. Great for checking
/// that every button/axis is where we think it is, without any USB setup.
pub fn dump() -> Result<()> {
    let mut c = deck::Controller::open()?;
    println!("reading {} (Ctrl+C to stop)", c.path.display());
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut prev = DeckState::default();
    loop {
        let Some(s) = c.read()? else { continue };
        if last.elapsed() < Duration::from_millis(100) || s == prev {
            continue;
        }
        let pressed: Vec<String> = format!("{:?}", s.buttons)
            .trim_start_matches("Buttons { ")
            .trim_end_matches(" }")
            .split(", ")
            .filter(|kv| kv.ends_with("true"))
            .map(|kv| kv.split(':').next().unwrap_or("").to_string())
            .collect();
        println!(
            "L({:6},{:6}) R({:6},{:6}) LT{:5} RT{:5} gyro{:?} [{}]",
            s.lx, s.ly, s.rx, s.ry, s.lt, s.rt, s.gyro, pressed.join(" ")
        );
        prev = s;
        last = Instant::now();
    }
}

/// The USB HID interface: HID class descriptor + interrupt IN/OUT endpoints.
fn hid_function() -> (CustomBuilder, EndpointSender, EndpointReceiver) {
    let (ep_in, in_dir) = EndpointDirection::device_to_host();
    let mut in_ep = Endpoint::custom(in_dir.with_queue_len(1), TransferType::Interrupt);
    in_ep.max_packet_size_hs = 64;
    in_ep.max_packet_size_ss = 64;
    in_ep.interval = 4; // high speed: 2^(4-1) * 125 us = 1 ms

    let (ep_out, out_dir) = EndpointDirection::host_to_device();
    let mut out_ep = Endpoint::custom(out_dir, TransferType::Interrupt);
    out_ep.max_packet_size_hs = 64;
    out_ep.max_packet_size_ss = 64;
    out_ep.interval = 4;

    let builder = Custom::builder().with_interface(
        Interface::new(Class::new(0x03, 0x00, 0x00), "DualSense")
            .with_custom_desc(CustomDesc::new(0x21, ds::hid_class_descriptor()))
            .with_endpoint(in_ep)
            .with_endpoint(out_ep),
    );
    (builder, ep_in, ep_out)
}

/// Becomes the controller until `stop`: switches the USB port to device
/// mode, registers the gadget and serves reports, calling `report` with the
/// status a few times a second. Puts the port back on the way out. Needs
/// root.
pub fn run(edge: bool, stop: &Arc<AtomicBool>, report: &(dyn Fn(Status) + Sync)) -> Result<()> {
    // Fail early with a clear message if we're not on a Deck.
    let hidraw = deck::find_hidraw()?;
    info!("found Deck controller at {}", hidraw.display());

    stop_other_instances();
    // Set last of all (it's dropped last): tells the watchdog we finished.
    let done = Arc::new(AtomicBool::new(false));
    let _done = SetOnDrop(&done);
    let switched = usb::enable_device_mode()?;
    let _port = Port { switched };
    let _ = usb_gadget::remove_all(); // clear leftover USB gadgets

    let phase = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let running = Arc::new(Mutex::new(Vec::new()));
    {
        let (stop, done, phase, running) = (stop.clone(), done.clone(), phase.clone(), running.clone());
        thread::spawn(move || watchdog(stop, done, phase, running, switched));
    }

    let id = machine_id();
    let mut mac = [id[0], id[1], id[2], id[3], id[4], id[5]];
    mac[0] = (mac[0] & 0xFE) | 0x02; // locally administered, unicast
    let serial: String = id[..6].iter().map(|b| format!("{b:02x}")).collect();

    let (builder, ep_in, ep_out) = hid_function();
    let (mut custom, handle) = builder.build();

    let (pid, product) = if edge {
        (ds::PID_DUALSENSE_EDGE, "DualSense Edge (deckpad)")
    } else {
        (ds::PID_DUALSENSE, "DualSense (deckpad)")
    };
    let mut gadget = Gadget::new(
        Class::INTERFACE_SPECIFIC,
        Id::new(ds::VID_SONY, pid),
        Strings::new("deckpad", product, serial),
    );
    gadget.device_release = 0x0100;
    let mut config = Config::new("deckpad");
    config.max_power = 500;
    let udc = default_udc().context("no USB device controller")?;
    let reg = gadget
        .with_config(config.with_function(handle))
        .bind(&udc)
        .context("failed to register USB gadget")?;
    info!("USB gadget up as {product}; plug the Deck into your PC");

    let state = Arc::new(Mutex::new(DeckState::default()));
    let latest = Arc::new(Mutex::new([0u8; ds::INPUT_REPORT_LEN]));
    let stats = Stats::default();
    match deck::Haptics::open() {
        Ok(h) => *lock(&stats.motors.0) = Some(h),
        Err(e) => warn!("no rumble: {e:#}"),
    }

    let reader_dead = Arc::new(AtomicBool::new(false));
    {
        let (state, dead) = (state.clone(), reader_dead.clone());
        thread::spawn(move || reader_loop(state, dead));
    }

    // Each thread sets `stop` when it ends, so one failing (or panicking)
    // brings the rest out instead of leaving them serving nothing. A panic
    // in any of them carries on out of the scope, through the cleanup below.
    let result = thread::scope(|s| {
        let (st, lt, sts, run) = (state.clone(), latest.clone(), &stats, &*running);
        s.spawn(move || {
            let _end = ThreadEnd::new("sender", stop, run);
            sender_loop(ep_in, st, lt, sts, stop)
        });
        s.spawn(move || {
            let _end = ThreadEnd::new("output", stop, run);
            output_loop(ep_out, sts, stop)
        });
        s.spawn(|| {
            let _end = ThreadEnd::new("status", stop, run);
            status_loop(&stats, edge, &reader_dead, stop, report)
        });
        let r = {
            let _end = ThreadEnd::new("control", stop, run);
            control_loop(&mut custom, &latest, mac, &stats, stop)
        };
        phase.store(1, Ordering::Relaxed);
        r
    });
    let result = if reader_dead.load(Ordering::Relaxed) {
        result.and(Err(anyhow::anyhow!("lost the Deck controller (reader crashed)")))
    } else {
        result
    };

    let t = Instant::now();
    info!("shutting down");
    phase.store(2, Ordering::Relaxed);
    stats.motors.stop();
    drop(custom);
    if let Err(e) = reg.remove() {
        warn!("failed to remove gadget: {e}");
    }
    info!("gadget removed ({} ms)", t.elapsed().as_millis());
    phase.store(3, Ordering::Relaxed);
    result
    // `_port` drops here (host mode), then `_done`.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panic in one thread must not leave the others serving forever, and
    /// must still run the cleanup in `run`'s drops (here, `cleaned`).
    #[test]
    fn a_panicking_thread_stops_the_rest_and_cleans_up() {
        let stop = AtomicBool::new(false);
        let cleaned = AtomicBool::new(false);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _cleanup = SetOnDrop(&cleaned);
            thread::scope(|s| {
                s.spawn(|| {
                    let _end = SetOnDrop(&stop);
                    panic!("boom");
                });
                // Stands in for the control loop: runs until told to stop.
                let _end = SetOnDrop(&stop);
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(TICK);
                }
            });
        }));
        assert!(outcome.is_err(), "the panic carries on out of the scope");
        assert!(cleaned.load(Ordering::Relaxed), "cleanup ran while unwinding");
    }

    #[test]
    fn locks_survive_a_panicking_holder() {
        let m = Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = thread::spawn(move || {
            let _g = m2.lock().unwrap();
            panic!("poison it");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*lock(&m), 1);
    }

    /// The FunctionFS blob must contain: interface desc (class 3), then the
    /// 9-byte HID descriptor, then two interrupt endpoints, for every speed.
    #[test]
    fn ffs_descriptors_look_like_hid() {
        let (builder, _, _) = hid_function();
        let (descs, _) = builder.ffs_descriptors_and_strings().unwrap();
        let hid: Vec<u8> = [vec![9, 0x21], ds::hid_class_descriptor()].concat();
        let count = descs.windows(hid.len()).filter(|w| *w == hid.as_slice()).count();
        assert!(count >= 2, "HID descriptor present for each speed, found {count}");
        let pos = descs.windows(hid.len()).position(|w| w == hid.as_slice()).unwrap();
        assert_eq!(descs[pos - 9..pos][..2], [9, 0x04], "interface desc right before");
        assert_eq!(descs[pos - 9 + 5], 0x03, "interface class HID");
        assert_eq!(descs[pos + 9..pos + 11], [7, 0x05], "endpoint right after");
        assert_eq!(descs[pos + 9 + 3] & 0x03, 0x03, "interrupt transfer");
    }
}
