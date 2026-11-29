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

/// Make sure a USB device controller exists. Returns true if the Deck's
/// port is in device mode because of us, so it should go back to host mode
/// on exit: either we switched it now, or a run that was killed before it
/// could clean up left it that way.
pub fn enable_device_mode() -> Result<bool> {
    modprobe("libcomposite");
    if has_udc() {
        let left_over = current_driver().as_deref() == Some("dwc3-pci");
        if left_over {
            info!("USB-C port is already in device mode (left by an earlier run)");
        }
        return Ok(left_over);
    }
    info!("switching USB-C port to device mode");
    if current_driver().as_deref() == Some("xhci_hcd") {
        fs::write("/sys/bus/pci/drivers/xhci_hcd/unbind", DECK_USB_PCI)
            .context("failed to unbind xhci_hcd (are you root?)")?;
    }
    // From here on the port has no host driver: on any failure, put it back
    // rather than leave it dead until a reboot.
    let switched = (|| {
        modprobe("dwc3-pci");
        fs::write("/sys/bus/pci/drivers/dwc3-pci/bind", DECK_USB_PCI).context(
            "failed to bind dwc3-pci. Is 'USB Dual Role Device' set to DRD in the Deck BIOS?",
        )?;
        for _ in 0..50 {
            if has_udc() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        bail!("no USB device controller appeared after switching modes")
    })();
    if switched.is_err() {
        restore_host_mode();
    }
    switched.map(|()| true)
}

/// PCI class of an xHCI host controller. With the BIOS set to DRD the port
/// shows up as a device controller instead (0x0c03fe), which xhci_hcd
/// doesn't drive: at boot it has no driver at all.
const CLASS_XHCI: &str = "0x0c0330";

/// Put the port back as it was at boot, so docks and USB sticks work again:
/// off dwc3-pci, and back on xhci_hcd if it's a host controller.
pub fn restore_host_mode() {
    info!("switching USB-C port back to host mode");
    let _ = fs::write("/sys/bus/pci/drivers/dwc3-pci/unbind", DECK_USB_PCI);
    let class = fs::read_to_string(format!("/sys/bus/pci/devices/{DECK_USB_PCI}/class")).unwrap_or_default();
    if class.trim() != CLASS_XHCI {
        return;
    }
    if !Path::new(&format!("/sys/bus/pci/drivers/xhci_hcd/{DECK_USB_PCI}")).exists()
        && let Err(e) = fs::write("/sys/bus/pci/drivers/xhci_hcd/bind", DECK_USB_PCI)
    {
        warn!("could not rebind xhci_hcd: {e} (a reboot fixes this)");
    }
}
