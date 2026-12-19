//! Virtual UHID mouse battery device so UPower / KDE Plasma display the mouse charge natively.

use anyhow::{Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Arc, Condvar, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tracing::{debug, warn};

const UHID_DEVICE_PATH: &str = "/dev/uhid";

const UHID_EVENT_SIZE: usize = 4376;
const UHID_DATA_MAX: usize = 4096;

const UHID_DESTROY: u32 = 1;
const UHID_START: u32 = 2;
const UHID_STOP: u32 = 3;
const UHID_GET_REPORT: u32 = 9;
const UHID_GET_REPORT_REPLY: u32 = 10;
const UHID_CREATE2: u32 = 11;
const UHID_INPUT2: u32 = 12;

const UHID_INPUT_REPORT: u8 = 2;
const BUS_USB: u16 = 0x0003;
const ERR_EIO: u16 = 5;

/// Non-Attack-Shark VID/PID so `DeviceManager` never mistakes the virtual battery for a real mouse.
pub const UHID_VENDOR_ID: u32 = 0x1209;
pub const UHID_PRODUCT_ID: u32 = 0xA303;
pub const BATTERY_REPORT_ID: u8 = 0x01;

/// HID Report Descriptor declaring a Mouse Application Collection with:
/// - Report ID 1: Generic Device Controls -> Battery Strength (0..=100)
/// - Report ID 2: Pointer (1 button + relative X/Y) so udev/UPower tag it `ID_INPUT_MOUSE=1` (`mouse` icon)
/// Report ID 2 is never emitted, so real mouse input is completely unaffected.
pub const MOUSE_BATTERY_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x02, // Usage (Mouse)
    0xA1, 0x01, // Collection (Application)
    0x85, BATTERY_REPORT_ID, // Report ID (1)
    0x05, 0x06, //   Usage Page (Generic Device Controls)
    0x09, 0x20, //   Usage (Battery Strength)
    0x15, 0x00, //   Logical Minimum (0)
    0x25, 0x64, //   Logical Maximum (100)
    0x75, 0x08, //   Report Size (8)
    0x95, 0x01, //   Report Count (1)
    0x81, 0x02, //   Input (Data, Var, Abs)
    0x85, 0x02, // Report ID (2) - Mouse pointer stub (never sent)
    0x09, 0x01, //   Usage (Pointer)
    0xA1, 0x00, //   Collection (Physical)
    0x05, 0x09, //     Usage Page (Button)
    0x19, 0x01, //     Usage Minimum (1)
    0x29, 0x01, //     Usage Maximum (1)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x75, 0x01, //     Report Size (1)
    0x95, 0x01, //     Report Count (1)
    0x81, 0x02, //     Input (Data, Var, Abs)
    0x75, 0x07, //     Report Size (7)
    0x95, 0x01, //     Report Count (1)
    0x81, 0x03, //     Input (Cnst, Var, Abs)
    0x05, 0x01, //     Usage Page (Generic Desktop)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x15, 0x81, //     Logical Minimum (-127)
    0x25, 0x7F, //     Logical Maximum (127)
    0x75, 0x08, //     Report Size (8)
    0x95, 0x02, //     Report Count (2)
    0x81, 0x06, //     Input (Data, Var, Rel)
    0xC0,       //   End Collection
    0xC0,       // End Collection
];

pub trait BatterySink {
    fn set_percentage(&self, percentage: u8) -> Result<()>;
}

pub struct UhidBatteryDevice {
    writer: Mutex<File>,
    percentage: Arc<AtomicU8>,
    alive: Arc<AtomicBool>,
    reader_thread: Option<JoinHandle<()>>,
}

impl UhidBatteryDevice {
    pub fn create(initial_percentage: u8) -> Result<Self> {
        let clamped = initial_percentage.min(100);
        let mut writer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(UHID_DEVICE_PATH)
            .with_context(|| format!("Failed to open {UHID_DEVICE_PATH}"))?;

        let mut reader = writer
            .try_clone()
            .context("Failed to clone /dev/uhid handle")?;
        let reply_writer = writer
            .try_clone()
            .context("Failed to clone /dev/uhid handle for replies")?;

        let percentage = Arc::new(AtomicU8::new(clamped));
        let alive = Arc::new(AtomicBool::new(true));
        let started = Arc::new((Mutex::new(false), Condvar::new()));

        let percentage_bg = Arc::clone(&percentage);
        let alive_bg = Arc::clone(&alive);
        let started_bg = Arc::clone(&started);

        let reader_thread = thread::Builder::new()
            .name("uhid-battery-reader".to_string())
            .spawn(move || {
                run_uhid_reader(&mut reader, reply_writer, &percentage_bg, &alive_bg, &started_bg);
            })
            .context("Failed to spawn UHID reader thread")?;

        let create_ev = build_create2_event(
            "Attack Shark X3 Max",
            "attack-shark-x3-battery",
            "as-x3-max-bat",
            UHID_VENDOR_ID,
            UHID_PRODUCT_ID,
            MOUSE_BATTERY_REPORT_DESCRIPTOR,
        );
        writer
            .write_all(&create_ev)
            .context("Failed to write UHID_CREATE2 event")?;

        // Wait briefly for the kernel hid-generic driver to start the device before sending INPUT2.
        let (lock, cvar) = &*started;
        let guard = lock.lock().unwrap();
        let _ = cvar
            .wait_timeout_while(guard, Duration::from_secs(2), |is_started| !*is_started)
            .unwrap();

        let input_ev = build_input2_battery_event(clamped);
        writer
            .write_all(&input_ev)
            .context("Failed to send initial UHID_INPUT2 battery report")?;

        Ok(Self {
            writer: Mutex::new(writer),
            percentage,
            alive,
            reader_thread: Some(reader_thread),
        })
    }

    pub fn percentage(&self) -> u8 {
        self.percentage.load(Ordering::Acquire)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

impl BatterySink for UhidBatteryDevice {
    fn set_percentage(&self, percentage: u8) -> Result<()> {
        let clamped = percentage.min(100);
        self.percentage.store(clamped, Ordering::Release);
        let input_ev = build_input2_battery_event(clamped);
        let mut writer = self.writer.lock().unwrap();
        writer
            .write_all(&input_ev)
            .context("Failed to send UHID_INPUT2 battery report")?;
        Ok(())
    }
}

impl Drop for UhidBatteryDevice {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(&build_destroy_event());
        }
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_uhid_reader(
    reader: &mut File,
    mut reply_writer: File,
    percentage: &AtomicU8,
    alive: &AtomicBool,
    started: &(Mutex<bool>, Condvar),
) {
    let mut buf = [0u8; UHID_EVENT_SIZE];
    while alive.load(Ordering::Acquire) {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                debug!("UHID reader stopped: {}", e);
                break;
            }
        };
        if n < 4 {
            continue;
        }
        let ev_type = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        match ev_type {
            UHID_START => {
                let (lock, cvar) = started;
                let mut guard = lock.lock().unwrap();
                *guard = true;
                cvar.notify_all();
            }
            UHID_STOP => {
                break;
            }
            UHID_GET_REPORT if n >= 10 => {
                let req_id = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
                let rnum = buf[8];
                let rtype = buf[9];
                let reply = if rtype == UHID_INPUT_REPORT && (rnum == BATTERY_REPORT_ID || rnum == 0) {
                    let pct = percentage.load(Ordering::Acquire);
                    build_get_report_reply_event(req_id, 0, &[BATTERY_REPORT_ID, pct])
                } else {
                    build_get_report_reply_event(req_id, ERR_EIO, &[])
                };
                if let Err(e) = reply_writer.write_all(&reply) {
                    warn!("Failed to write UHID_GET_REPORT_REPLY: {}", e);
                    break;
                }
            }
            _ => {}
        }
    }
    alive.store(false, Ordering::Release);
}

fn write_padded_str(dst: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(dst.len().saturating_sub(1));
    dst[..len].copy_from_slice(&bytes[..len]);
}

pub fn build_create2_event(
    name: &str,
    phys: &str,
    uniq: &str,
    vendor: u32,
    product: u32,
    rd: &[u8],
) -> Vec<u8> {
    let mut ev = vec![0u8; UHID_EVENT_SIZE];
    ev[0..4].copy_from_slice(&UHID_CREATE2.to_le_bytes());
    write_padded_str(&mut ev[4..132], name);
    write_padded_str(&mut ev[132..196], phys);
    write_padded_str(&mut ev[196..260], uniq);

    let rd_len = rd.len().min(UHID_DATA_MAX);
    ev[260..262].copy_from_slice(&(rd_len as u16).to_le_bytes());
    ev[262..264].copy_from_slice(&BUS_USB.to_le_bytes());
    ev[264..268].copy_from_slice(&vendor.to_le_bytes());
    ev[268..272].copy_from_slice(&product.to_le_bytes());
    ev[272..276].copy_from_slice(&1u32.to_le_bytes()); // version
    ev[276..280].copy_from_slice(&0u32.to_le_bytes()); // country
    ev[280..280 + rd_len].copy_from_slice(&rd[..rd_len]);
    ev
}

pub fn build_input2_battery_event(percentage: u8) -> Vec<u8> {
    let mut ev = vec![0u8; UHID_EVENT_SIZE];
    ev[0..4].copy_from_slice(&UHID_INPUT2.to_le_bytes());
    ev[4..6].copy_from_slice(&2u16.to_le_bytes());
    ev[6] = BATTERY_REPORT_ID;
    ev[7] = percentage.min(100);
    ev
}

pub fn build_get_report_reply_event(req_id: u32, err: u16, data: &[u8]) -> Vec<u8> {
    let mut ev = vec![0u8; UHID_EVENT_SIZE];
    ev[0..4].copy_from_slice(&UHID_GET_REPORT_REPLY.to_le_bytes());
    ev[4..8].copy_from_slice(&req_id.to_le_bytes());
    ev[8..10].copy_from_slice(&err.to_le_bytes());
    let len = data.len().min(UHID_DATA_MAX);
    ev[10..12].copy_from_slice(&(len as u16).to_le_bytes());
    ev[12..12 + len].copy_from_slice(&data[..len]);
    ev
}

pub fn build_destroy_event() -> Vec<u8> {
    let mut ev = vec![0u8; UHID_EVENT_SIZE];
    ev[0..4].copy_from_slice(&UHID_DESTROY.to_le_bytes());
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create2_event_encodes_expected_offsets_and_descriptor() {
        let ev = build_create2_event(
            "Attack Shark X3 Max",
            "attack-shark-x3-battery",
            "as-x3-max-bat",
            0x1209,
            0xA303,
            MOUSE_BATTERY_REPORT_DESCRIPTOR,
        );
        assert_eq!(ev.len(), UHID_EVENT_SIZE);
        assert_eq!(u32::from_le_bytes(ev[0..4].try_into().unwrap()), UHID_CREATE2);
        assert!(ev[4..24].starts_with(b"Attack Shark X3 Max\0"));
        assert!(ev[132..156].starts_with(b"attack-shark-x3-battery\0"));
        assert!(ev[196..210].starts_with(b"as-x3-max-bat\0"));
        assert_eq!(
            u16::from_le_bytes(ev[260..262].try_into().unwrap()) as usize,
            MOUSE_BATTERY_REPORT_DESCRIPTOR.len()
        );
        assert_eq!(u16::from_le_bytes(ev[262..264].try_into().unwrap()), BUS_USB);
        assert_eq!(u32::from_le_bytes(ev[264..268].try_into().unwrap()), 0x1209);
        assert_eq!(u32::from_le_bytes(ev[268..272].try_into().unwrap()), 0xA303);
        assert_eq!(
            &ev[280..280 + MOUSE_BATTERY_REPORT_DESCRIPTOR.len()],
            MOUSE_BATTERY_REPORT_DESCRIPTOR
        );
    }

    #[test]
    fn input2_event_clamps_percentage_and_uses_report_id_1() {
        let ev = build_input2_battery_event(140);
        assert_eq!(ev.len(), UHID_EVENT_SIZE);
        assert_eq!(u32::from_le_bytes(ev[0..4].try_into().unwrap()), UHID_INPUT2);
        assert_eq!(u16::from_le_bytes(ev[4..6].try_into().unwrap()), 2);
        assert_eq!(ev[6], BATTERY_REPORT_ID);
        assert_eq!(ev[7], 100);
    }

    #[test]
    fn get_report_reply_encodes_id_error_and_payload() {
        let ev = build_get_report_reply_event(42, 0, &[BATTERY_REPORT_ID, 80]);
        assert_eq!(u32::from_le_bytes(ev[0..4].try_into().unwrap()), UHID_GET_REPORT_REPLY);
        assert_eq!(u32::from_le_bytes(ev[4..8].try_into().unwrap()), 42);
        assert_eq!(u16::from_le_bytes(ev[8..10].try_into().unwrap()), 0);
        assert_eq!(u16::from_le_bytes(ev[10..12].try_into().unwrap()), 2);
        assert_eq!(&ev[12..14], &[0x01, 80]);
    }

    #[test]
    #[ignore = "requires /dev/uhid permissions and live kernel uhid module"]
    fn live_uhid_device_registers_power_supply() {
        let dev = UhidBatteryDevice::create(70).expect("create /dev/uhid device");
        std::thread::sleep(Duration::from_millis(800));
        let entries: Vec<_> = std::fs::read_dir("/sys/class/power_supply")
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("as-x3-max-bat"))
            .collect();
        assert!(!entries.is_empty(), "expected power_supply entry in /sys/class/power_supply");
        let cap_path = format!("/sys/class/power_supply/{}/capacity", entries[0]);
        let cap = std::fs::read_to_string(&cap_path).unwrap();
        assert_eq!(cap.trim(), "70");
        dev.set_percentage(40).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let cap2 = std::fs::read_to_string(&cap_path).unwrap();
        assert_eq!(cap2.trim(), "40");
        drop(dev);
    }
}
