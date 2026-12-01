<p align="center">
  <img src="docs/images/icon.svg" width="112" alt="">
</p>

<h1 align="center">Deckpad</h1>

<p align="center">
  Turn your Steam Deck into a <b>wired DualSense Edge</b> for your PC.<br>
  Plug in a USB-C cable and play. Nothing to install on the PC.
</p>

<p align="center">
  <a href="https://avon662.github.io/deckpad/"><b>Website</b></a> ·
  <a href="https://github.com/Avon662/deckpad/releases/latest"><b>Download</b></a>
</p>

<p align="center">
  <img src="docs/images/connected.png" width="720" alt="Deckpad's window: the Deck drawn to scale with every control live, connected as a DualSense Edge">
</p>

Your PC sees a real DualSense Edge, so Windows, Linux, Steam, SDL games and
anything else that supports PlayStation controllers work as they are.
Everything comes through: sticks, triggers, gyro, both trackpads, the
four back buttons and rumble.

## What you get

- **The whole controller.** Sticks and triggers at full resolution, gyro and
  accelerometer in real units, both trackpads as the two halves of the
  DualSense touchpad, L4/L5/R4/R5 as the Edge's paddles and Fn buttons.
- **Rumble.** Games' vibration runs the Deck's motors.
- **Nothing dropped.** A fresh report goes out every time the PC polls,
  1000 times a second.
- **A window that shows it all.** The Deck drawn to scale from Valve's CAD,
  every button, stick and trackpad live, the gyro on its screen, and whether
  the PC is connected.
- **DualSense or DualSense Edge.** One switch, for games that don't know the
  Edge yet.
- **Screen off.** Black out the Deck's screen while you play; press a volume
  button to wake it.
- **Leaves no trace.** Quit (or crash) and the USB port goes straight back to
  normal. Steam's own buttons keep working while it runs.

<p align="center">
  <img src="docs/images/plain.png" width="400" alt="Plain DualSense mode: the back buttons fade out">
  <img src="docs/images/waiting.png" width="400" alt="Deckpad's window waiting for the PC to connect over USB-C">
</p>

## Mapping

| Deck | DualSense Edge |
|---|---|
| A / B / X / Y | Cross / Circle / Square / Triangle |
| View / Menu | Create / Options |
| Steam | PS |
| ··· (Quick Access) | Mic |
| L4 / R4 | left / right Fn |
| L5 / R5 | left / right back paddle |
| Left / right trackpad | left / right half of the touchpad (click = touchpad click) |
| Gyro + accelerometer | motion sensors |
| Deck battery | controller battery |
| Rumble (from the PC) | the Deck's rumble motors |

## Install

**1. Enable USB device mode in the BIOS** (once). Shut the Deck down, hold
**Volume Up** and press **Power**, then Setup Utility → Advanced → USB
Configuration → USB Dual Role Device → **DRD**, and Exit Saving Changes.

**2. Set a password** if you never have: open Konsole in Desktop Mode and
run `passwd`. The installer needs it once.

**3. Install.** Download `deckpad-steamdeck.tar.gz` from
[Releases](../../releases), unpack it in Desktop Mode and double-click
**install.sh**. It asks for your password and:

- puts Deckpad in `/home/.deckpad` (survives SteamOS updates),
- allows exactly one thing without a password afterwards: switching the USB
  port to controller mode,
- adds **Deckpad** to your Steam library with its own artwork.

**4. Play.** In Gaming Mode, launch Deckpad from your library and plug the
Deck into your PC.

To remove everything, double-click **uninstall.sh**.

## How it works

One program, two halves. The **window** runs as you: it reads the Deck's
controller, draws it, and has the buttons. Pressing Start runs the same
program again as `sudo deckpad serve`, the small root half that switches the
Deck's USB-C port into device mode and presents a DualSense over USB
(FunctionFS). The two talk over a pipe, and `serve` stops the moment the
window does, so the port can't be left behind in device mode.

Running as a Steam "game" matters: while it's in front, Steam ignores the
controller for its own menus, so you don't steer the Deck while you play.

A few other useful commands:

```
deckpad dump                  # print what the controller reads (no USB needed)
deckpad rumble 200 80 1       # run the motors: strong, weak, seconds
deckpad --demo --windowed     # preview the window anywhere
```

## Building

```
cargo build --release
```

That builds and runs anywhere for `--demo`. For the Deck, build against an
older glibc than SteamOS ships so the binary runs there, and package it:

```
./dist/release.sh             # builds in Debian bookworm, writes deckpad-steamdeck.tar.gz
```

## Troubleshooting

- **"Couldn't start: failed to bind dwc3-pci":** USB Dual Role Device isn't
  set to DRD in the BIOS (step 1).
- **"sudo wants a password":** run the installer again.
- **Logs:** start `/home/.deckpad/deckpad` from Konsole; its log, and the USB
  side's, print there. `sudo RUST_LOG=debug /home/.deckpad/deckpad serve`
  runs the controller alone and shows every USB request.
- **Docks or USB sticks stop working:** quit Deckpad, which gives the port
  back, or reboot.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.

## Credits

- The Deck's proportions are measured from Valve's
  [Steam Deck CAD](https://gitlab.steamos.cloud/SteamHardware/SteamDeck)
  (CC BY-NC-SA 4.0). No CAD files are included.
- The window's text is [Inter](https://rsms.me/inter/) by Rasmus Andersson
  (SIL Open Font License, [OFL-Inter.txt](assets/fonts/OFL-Inter.txt)).
- The glyph shader is ported from Eric Lengyel's
  [Slug reference shaders](https://github.com/EricLengyel/Slug),
  Copyright (c) 2017 Eric Lengyel, under the MIT license
  ([LICENSE-SLUG.txt](src/bin/deckpad/shaders/LICENSE-SLUG.txt)). The Slug
  patent was dedicated to the public domain in March 2026.
- The controller protocol details follow Linux's `hid-steam` and
  `hid-playstation` drivers.

Release downloads carry these notices, and those of every crate built in,
in `licenses/`.

Not affiliated with Valve or Sony. Steam Deck, DualSense and PlayStation are
their owners' trademarks.
