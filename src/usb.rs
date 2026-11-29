//! Switching the Deck's USB-C port into device ("gadget") mode and back.
//!
//! Requires "USB Dual Role Device = DRD" in the Deck BIOS. The Deck's port
//! controller is PCI 0000:04:00.3; in host mode it's driven by xhci_hcd, in
//! gadget mode by dwc3-pci.

use anyhow::{bail, Context, Result};
use log::{info, warn};
use std::{fs, path::Path, process::Command, thread, time::Duration};

const DECK_USB_PCI: &str = "0000:04:00.3";

fn modprobe(module: &str) {
    match Command::new("modprobe").arg(module).status() {
        Ok(s) if s.success() => {}
        _ => warn!("modprobe {module} failed (may be built in, continuing)"),
    }
}

fn has_udc() -> bool {
    fs::read_dir("/sys/class/udc").map(|mut d| d.next().is_some()).unwrap_or(false)
}

fn current_driver() -> Option<String> {
    let link = fs::read_link(format!("/sys/bus/pci/devices/{DECK_USB_PCI}/driver")).ok()?;
    Some(link.file_name()?.to_string_lossy().into_owned())
}

/// Make sure a USB device controller exists. Returns true if we had to
/// switch the port from host mode (so we should switch it back on exit).
pub fn enable_device_mode() -> Result<bool> {
    modprobe("libcomposite");
    if has_udc() {
        return Ok(false);
    }
    info!("switching USB-C port to device mode");
    if current_driver().as_deref() == Some("xhci_hcd") {
        fs::write("/sys/bus/pci/drivers/xhci_hcd/unbind", DECK_USB_PCI)
            .context("failed to unbind xhci_hcd (are you root?)")?;
    }
    modprobe("dwc3-pci");
    fs::write("/sys/bus/pci/drivers/dwc3-pci/bind", DECK_USB_PCI).context(
        "failed to bind dwc3-pci. Is 'USB Dual Role Device' set to DRD in the Deck BIOS?",
    )?;
    for _ in 0..50 {
        if has_udc() {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!("no USB device controller appeared after switching modes")
}

/// Put the port back in normal host mode so docks and USB sticks work again.
pub fn restore_host_mode() {
    info!("switching USB-C port back to host mode");
    let _ = fs::write("/sys/bus/pci/drivers/dwc3-pci/unbind", DECK_USB_PCI);
    if !Path::new(&format!("/sys/bus/pci/drivers/xhci_hcd/{DECK_USB_PCI}")).exists()
        && let Err(e) = fs::write("/sys/bus/pci/drivers/xhci_hcd/bind", DECK_USB_PCI) {
            warn!("could not rebind xhci_hcd: {e} (a reboot fixes this)");
        }
}
