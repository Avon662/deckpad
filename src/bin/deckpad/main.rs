//! deckpad: use a Steam Deck as a wired DualSense Edge controller.
//!
//! One binary, two roles. Run plainly it's the window: the Deck's controls
//! live, whether the PC is connected, and Start/Stop, Screen off and Quit,
//! drawn with distance-field shapes and vector text on wgpu. Start runs this same binary again as `sudo deckpad serve`, the
//! root half that rewires the USB port and is the controller; it lives
//! exactly as long as the window does.
//!
//! Launched from Steam as a non-Steam game it goes fullscreen and starts
//! right away; quitting stops it and gives the USB port back.

mod gpu;
mod serve;
mod service;
mod source;
mod typeface;
mod ui;
mod view;
mod volume;

use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often to draw while the screen is off.
const BLACK_TICK: Duration = Duration::from_millis(100);

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Fullscreen, Window, WindowId},
};

use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};

use gpu::Gpu;
use service::Link;
use view::Ui;

const USAGE: &str = "\
deckpad - use your Steam Deck as a wired DualSense Edge

USAGE: deckpad [--windowed] [--demo] [--shot FILE.png [--at SECONDS] [--size WxH]]
       sudo deckpad serve [--mode edge|plain]
       deckpad dump
       deckpad rumble STRONG WEAK [SECONDS]

  (no command)  open the window; it starts the controller itself
  serve         be the controller, without a window (needs root)
  dump          print what the Deck's controller reads, to check it
  rumble        run the Deck's motors (0-255 each, default 1 second), to check them

Window options:
  --windowed  don't go fullscreen (the default on a Steam Deck)
  --demo      script the controller and the connection, for a preview
  --shot      render one frame offscreen to a PNG and exit (implies --demo)
  --at        how many seconds into the demo the shot is taken (default 3.3)
  --size      shot size in pixels (default 1280x800, the Deck's screen)
  --state     for shots: stopped, starting, waiting, connected, failed,
              notinstalled, nocontroller or screenoff
  --plain     for shots: plain DualSense mode";

struct Options {
    windowed: bool,
    demo: bool,
    shot: Option<String>,
    at: f32,
    size: (u32, u32),
    state: Option<String>,
    plain: bool,
}

fn options() -> Result<Options, String> {
    let mut o = Options {
        windowed: false,
        demo: false,
        shot: None,
        at: 3.3,
        size: (1280, 800),
        state: None,
        plain: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--windowed" => o.windowed = true,
            "--plain" => o.plain = true,
            "--state" => o.state = Some(args.next().ok_or("--state needs a name")?),
            "--demo" => o.demo = true,
            "--shot" => o.shot = Some(args.next().ok_or("--shot needs a file")?),
            "--at" => {
                o.at = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--at needs seconds")?
            }
            "--size" => {
                let v = args.next().unwrap_or_default();
                let (w, h) = v.split_once('x').ok_or("--size takes WxH")?;
                o.size = (
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                );
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    Ok(o)
}

fn on_a_deck() -> bool {
    let name = std::fs::read_to_string("/sys/devices/virtual/dmi/id/product_name").unwrap_or_default();
    matches!(name.trim(), "Jupiter" | "Galileo")
}

/// Renders the demo `at` seconds in, at 60 fps so the animations are where
/// they'd be live, and writes the last frame.
fn shot(o: &Options, path: &str) -> Result<(), String> {
    let (at, (w, h)) = (o.at, o.size);
    let mut gpu = pollster::block_on(Gpu::headless(w, h))?;
    let mut ui = Ui::new(true);
    if o.plain {
        ui.service.edge = false;
    }
    ui.forced = match o.state.as_deref() {
        None | Some("nocontroller" | "screenoff") => None,
        Some("stopped") => Some(Link::Stopped),
        Some("starting") => Some(Link::Starting),
        Some("waiting") => Some(Link::Waiting),
        Some("connected") => Some(Link::Connected { poll_hz: 1000 }),
        Some("notinstalled") => Some(Link::NotInstalled),
        Some("failed") => Some(Link::Failed(
            "failed to bind dwc3-pci. Is 'USB Dual Role Device' set to DRD in the BIOS?".into(),
        )),
        Some(other) => return Err(format!("unknown state {other}")),
    };
    ui.no_controller = o.state.as_deref() == Some("nocontroller");
    if o.state.as_deref() == Some("screenoff") {
        ui.screen_off();
    }
    let frames = (at * 60.0).round().max(1.0) as u32;
    for _ in 0..frames {
        ui.frame(1.0 / 60.0, w, h);
    }
    gpu.render(&ui.frame, ui.fonts.atlas())?;
    let pixels = gpu.read_pixels().ok_or("no pixels")?;
    let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder
        .write_header()
        .and_then(|mut wr| wr.write_image_data(&pixels))
        .map_err(|e| e.to_string())?;
    println!("saved {path}");
    Ok(())
}

struct App {
    options: Options,
    ui: Ui,
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    last: Instant,
    error: Option<String>,
    /// When quitting began. The window is hidden at once; the process stays
    /// until the controller has given the USB port back (or QUIT_WAIT).
    quitting: Option<Instant>,
}

impl App {
    fn exit(&mut self, event_loop: &ActiveEventLoop) {
        if self.quitting.is_none() {
            self.quitting = Some(Instant::now());
            self.ui.service.stop();
            if let Some(w) = &self.window {
                w.set_visible(false);
            }
        }
        self.finish_quitting(event_loop);
    }

    /// Exits once the controller is gone, checking again every few ms.
    fn finish_quitting(&mut self, event_loop: &ActiveEventLoop) {
        let Some(since) = self.quitting else { return };
        if self.ui.service.idle() || since.elapsed() > service::QUIT_WAIT {
            eprintln!("deckpad: quit after {} ms", since.elapsed().as_millis());
            event_loop.exit();
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(10)));
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("Deckpad")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        // The app id (Wayland) and class (X11) match deckpad.desktop, so the
        // desktop shows the installed icon for the window.
        attrs = WindowAttributesExtWayland::with_name(attrs, "deckpad", "deckpad");
        attrs = WindowAttributesExtX11::with_name(attrs, "deckpad", "deckpad");
        if !self.options.windowed && on_a_deck() {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.error = Some(format!("couldn't open a window: {e}"));
                return self.exit(event_loop);
            }
        };
        match pollster::block_on(Gpu::window(window.clone())) {
            Ok(gpu) => self.gpu = Some(gpu),
            Err(e) => {
                self.error = Some(e);
                return self.exit(event_loop);
            }
        }
        self.window = Some(window);
        self.last = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.exit(event_loop),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.ui.pointer_moved([position.x as f32, position.y as f32]);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => self.ui.pointer_down(),
                ElementState::Released => self.ui.pointer_up(),
            },
            WindowEvent::Touch(t) => {
                let at = [t.location.x as f32, t.location.y as f32];
                match t.phase {
                    TouchPhase::Started => self.ui.touch(at, true),
                    TouchPhase::Moved => self.ui.pointer_moved(at),
                    TouchPhase::Ended => self.ui.touch(at, false),
                    TouchPhase::Cancelled => self.ui.pointer_moved([-1.0, -1.0]),
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                match event.logical_key {
                    // Desktop mode: the volume keys reach us. (In Game Mode
                    // Steam takes them; the volume watch catches that.)
                    Key::Named(
                        NamedKey::AudioVolumeUp | NamedKey::AudioVolumeDown | NamedKey::AudioVolumeMute,
                    ) => self.ui.wake(),
                    _ if self.ui.blank() => {}
                    Key::Named(NamedKey::ArrowLeft) => self.ui.move_focus([-1.0, 0.0]),
                    Key::Named(NamedKey::ArrowRight) => self.ui.move_focus([1.0, 0.0]),
                    Key::Named(NamedKey::ArrowUp) => self.ui.move_focus([0.0, -1.0]),
                    Key::Named(NamedKey::ArrowDown) => self.ui.move_focus([0.0, 1.0]),
                    Key::Named(NamedKey::Tab) => self.ui.step_focus(1),
                    Key::Named(NamedKey::Enter | NamedKey::Space) => self.ui.activate_focused(),
                    Key::Named(NamedKey::Escape) => self.ui.quit = true,
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => {
                let Some(gpu) = &mut self.gpu else { return };
                let now = Instant::now();
                // Clamped so a stall (or a suspend) doesn't fling the springs.
                let dt = (now - self.last).as_secs_f32().min(0.1);
                self.last = now;
                let (w, h) = gpu.size();
                self.ui.frame(dt, w, h);
                match gpu.render(&self.ui.frame, self.ui.fonts.atlas()) {
                    Ok(true) => {}
                    // Nothing blocked on vsync; wait about a frame instead.
                    Ok(false) => std::thread::sleep(std::time::Duration::from_millis(16)),
                    Err(e) => {
                        self.error = Some(e);
                        self.exit(event_loop);
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.ui.quit || self.quitting.is_some() {
            return self.exit(event_loop);
        }
        let Some(w) = &self.window else { return };
        if self.ui.idle_black() {
            // Screen off and settled: a frame every 100 ms is enough to
            // notice the volume moving, and keeps the GPU idle.
            let next = self.last + BLACK_TICK;
            if Instant::now() >= next {
                w.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(next.max(Instant::now() + BLACK_TICK / 4)));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
            w.request_redraw();
        }
    }
}

/// `deckpad rumble STRONG WEAK [SECONDS]`: runs the motors, then stops.
fn rumble(args: &[String]) -> i32 {
    let arg = |i: usize| args.get(i).and_then(|a| a.parse::<f32>().ok());
    let (Some(strong), Some(weak)) = (arg(0), arg(1)) else {
        eprintln!("usage: deckpad rumble STRONG WEAK [SECONDS]  (0-255 each)");
        return 2;
    };
    let secs = arg(2).unwrap_or(1.0);
    let mut h = match deckpad::deck::Haptics::open() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("deckpad: {e:#}");
            return 1;
        }
    };
    let level = |v: f32| v.clamp(0.0, 255.0) as u8;
    let run = h
        .rumble(level(strong), level(weak))
        .map(|_| std::thread::sleep(Duration::from_secs_f32(secs)));
    let stop = h.rumble(0, 0);
    match run.and(stop) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("deckpad: {e}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => std::process::exit(serve::main(&args[1..])),
        Some("rumble") => std::process::exit(rumble(&args[1..])),
        Some("dump") => {
            if let Err(e) = deckpad::serve::dump() {
                eprintln!("deckpad: {e:#}");
                std::process::exit(1);
            }
            return;
        }
        _ => {}
    }
    let options = match options() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Some(path) = &options.shot {
        if let Err(e) = shot(&options, path) {
            eprintln!("deckpad: {e}");
            std::process::exit(1);
        }
        return;
    }
    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("deckpad: no display: {e}");
            std::process::exit(1);
        }
    };
    // Each frame asks for the next (about_to_wait); the pace comes from
    // vsync in present, not from polling.
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        ui: Ui::new(options.demo),
        options,
        window: None,
        gpu: None,
        last: Instant::now(),
        error: None,
        quitting: None,
    };
    let result = event_loop.run_app(&mut app);
    if let Some(e) = app.error {
        eprintln!("deckpad: {e}");
        std::process::exit(1);
    }
    if let Err(e) = result {
        eprintln!("deckpad: {e}");
        std::process::exit(1);
    }
}
