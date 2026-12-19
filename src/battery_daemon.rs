//! Background wireless battery monitor bridging HID report `0x03` to UHID / UPower.

use anyhow::{Context, Result};
use std::ffi::{CStr, CString};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

use crate::protocol::{constants::*, BatteryStatus};
use crate::uhid_battery::{BatterySink, UhidBatteryDevice};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidDeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface_number: i32,
    pub usage_page: u16,
    pub path: CString,
}

pub trait StatusHandle {
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
}

pub trait BatteryBackend {
    fn enumerate(&mut self) -> Result<Vec<HidDeviceInfo>>;
    fn open_status(&mut self, path: &CStr) -> Result<Box<dyn StatusHandle>>;
    fn create_uhid(&mut self, initial_percentage: u8) -> Result<Box<dyn ManagedBatterySink>>;
}

pub trait ManagedBatterySink: BatterySink {
    fn is_alive(&self) -> bool;
}

impl ManagedBatterySink for UhidBatteryDevice {
    fn is_alive(&self) -> bool {
        UhidBatteryDevice::is_alive(self)
    }
}

struct SystemStatusHandle(hidapi::HidDevice);

impl StatusHandle for SystemStatusHandle {
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.0.read_timeout(buf, timeout_ms).map_err(Into::into)
    }
}

#[derive(Default)]
pub struct SystemBatteryBackend {
    api: Option<hidapi::HidApi>,
}

impl SystemBatteryBackend {
    fn ensure_api(&mut self) -> Result<&mut hidapi::HidApi> {
        if self.api.is_none() {
            let api = hidapi::HidApi::new().context("Failed to initialize HID API")?;
            self.api = Some(api);
        }
        Ok(self.api.as_mut().unwrap())
    }
}

impl BatteryBackend for SystemBatteryBackend {
    fn enumerate(&mut self) -> Result<Vec<HidDeviceInfo>> {
        let api = self.ensure_api()?;
        if let Err(e) = api.refresh_devices() {
            warn!("HID device refresh failed: {}", e);
        }
        Ok(api
            .device_list()
            .map(|info| HidDeviceInfo {
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                interface_number: info.interface_number(),
                usage_page: info.usage_page(),
                path: info.path().to_owned(),
            })
            .collect())
    }

    fn open_status(&mut self, path: &CStr) -> Result<Box<dyn StatusHandle>> {
        let api = self.ensure_api()?;
        let dev = api.open_path(path).context("Failed to open HID status path")?;
        Ok(Box::new(SystemStatusHandle(dev)))
    }

    fn create_uhid(&mut self, initial_percentage: u8) -> Result<Box<dyn ManagedBatterySink>> {
        Ok(Box::new(UhidBatteryDevice::create(initial_percentage)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransportState {
    Disconnected,
    WiredUsb,
    Wireless24G,
    OpenError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    Continue,
    Sleep(Duration),
}

pub struct BatteryMonitorConfig {
    pub enum_interval: Duration,
    pub read_timeout: Duration,
    pub stale_timeout: Duration,
}

impl Default for BatteryMonitorConfig {
    fn default() -> Self {
        Self {
            enum_interval: Duration::from_secs(2),
            read_timeout: Duration::from_millis(500),
            stale_timeout: Duration::from_secs(180),
        }
    }
}

pub struct BatteryMonitor {
    backend: Box<dyn BatteryBackend>,
    config: BatteryMonitorConfig,
    status_handle: Option<Box<dyn StatusHandle>>,
    status_path: Option<CString>,
    uhid: Option<Box<dyn ManagedBatterySink>>,
    last_percentage: Option<u8>,
    last_packet_at: Option<Instant>,
    last_enum_at: Option<Instant>,
    transport_state: Option<TransportState>,
}

impl BatteryMonitor {
    pub fn new(backend: Box<dyn BatteryBackend>, config: BatteryMonitorConfig) -> Self {
        Self {
            backend,
            config,
            status_handle: None,
            status_path: None,
            uhid: None,
            last_percentage: None,
            last_packet_at: None,
            last_enum_at: None,
            transport_state: None,
        }
    }

    pub fn current_percentage(&self) -> Option<u8> {
        self.last_percentage
    }

    pub fn has_virtual_device(&self) -> bool {
        self.uhid.is_some()
    }

    fn drop_uhid(&mut self) {
        self.uhid = None;
        self.last_percentage = None;
        self.last_packet_at = None;
    }

    fn drop_status_handle(&mut self) {
        self.status_handle = None;
        self.status_path = None;
    }

    fn select_wireless_status_path(devices: &[HidDeviceInfo]) -> Option<CString> {
        let wireless: Vec<&HidDeviceInfo> = devices
            .iter()
            .filter(|d| d.vendor_id == VENDOR_ID && d.product_id == PRODUCT_ID_24G)
            .collect();
        wireless
            .iter()
            .find(|d| d.usage_page == STATUS_USAGE_PAGE)
            .or_else(|| wireless.iter().find(|d| d.interface_number == 2))
            .map(|d| d.path.clone())
    }

    pub fn step(&mut self, now: Instant) -> StepAction {
        if let Some(sink) = &self.uhid {
            if !sink.is_alive() {
                warn!("Virtual UHID battery device stopped unexpectedly; resetting");
                self.drop_uhid();
            }
        }

        let need_enum = self.status_handle.is_none()
            || self
                .last_enum_at
                .is_none_or(|t| now.saturating_duration_since(t) >= self.config.enum_interval);

        if need_enum {
            self.last_enum_at = Some(now);
            match self.backend.enumerate() {
                Ok(devices) => {
                    let is_wired = devices
                        .iter()
                        .any(|d| d.vendor_id == VENDOR_ID && WIRED_PRODUCT_IDS.contains(&d.product_id));

                    if is_wired {
                        if self.transport_state != Some(TransportState::WiredUsb) {
                            info!("Attack Shark X3 connected via USB cable; hiding wireless battery");
                            self.transport_state = Some(TransportState::WiredUsb);
                        }
                        self.drop_status_handle();
                        self.drop_uhid();
                        return StepAction::Sleep(self.config.enum_interval);
                    }

                    let Some(target_path) = Self::select_wireless_status_path(&devices) else {
                        if self.transport_state != Some(TransportState::Disconnected) {
                            info!("Attack Shark 2.4G wireless receiver not present");
                            self.transport_state = Some(TransportState::Disconnected);
                        }
                        self.drop_status_handle();
                        self.drop_uhid();
                        return StepAction::Sleep(self.config.enum_interval);
                    };

                    if self.status_handle.is_none() || self.status_path.as_ref() != Some(&target_path) {
                        self.drop_status_handle();
                        match self.backend.open_status(&target_path) {
                            Ok(handle) => {
                                info!("Monitoring Attack Shark X3 wireless battery on {:?}", target_path);
                                self.status_handle = Some(handle);
                                self.status_path = Some(target_path);
                                self.transport_state = Some(TransportState::Wireless24G);
                            }
                            Err(e) => {
                                if self.transport_state != Some(TransportState::OpenError) {
                                    warn!("Could not open wireless status interface {:?}: {}", target_path, e);
                                    self.transport_state = Some(TransportState::OpenError);
                                }
                                return StepAction::Sleep(self.config.enum_interval);
                            }
                        }
                    } else {
                        self.transport_state = Some(TransportState::Wireless24G);
                    }
                }
                Err(e) => {
                    warn!("HID enumeration failed: {}", e);
                    self.drop_status_handle();
                    return StepAction::Sleep(self.config.enum_interval);
                }
            }
        }

        let Some(handle) = self.status_handle.as_ref() else {
            return StepAction::Sleep(self.config.enum_interval);
        };

        let mut buf = [0u8; 32];
        let timeout_ms = self.config.read_timeout.as_millis().min(i32::MAX as u128) as i32;
        let first_read = handle.read_timeout(&mut buf, timeout_ms);

        let mut latest_status: Option<BatteryStatus> = None;
        match first_read {
            Ok(mut n) => {
                const MAX_DRAIN_READS: usize = 32;
                let mut reads = 0usize;
                while n > 0 {
                    if let Some(status) = BatteryStatus::parse(&buf[..n]) {
                        latest_status = Some(status);
                    }
                    reads += 1;
                    if reads >= MAX_DRAIN_READS {
                        break;
                    }
                    match handle.read_timeout(&mut buf, 0) {
                        Ok(next) => n = next,
                        Err(e) => {
                            debug!("HID status handle drain error ({}); will re-enumerate", e);
                            self.drop_status_handle();
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                debug!("HID status handle read error ({}); will re-enumerate", e);
                self.drop_status_handle();
                return StepAction::Sleep(Duration::from_millis(250));
            }
        }

        if let Some(status) = latest_status {
            self.last_packet_at = Some(now);
            if let Some(sink) = &self.uhid {
                if self.last_percentage != Some(status.percentage) {
                    match sink.set_percentage(status.percentage) {
                        Ok(()) => {
                            info!(
                                "Updated virtual mouse battery: {}% (sleeping={})",
                                status.percentage, status.is_sleeping
                            );
                            self.last_percentage = Some(status.percentage);
                        }
                        Err(e) => {
                            warn!("Failed updating UHID battery: {}; recreating", e);
                            self.drop_uhid();
                        }
                    }
                }
            } else {
                match self.backend.create_uhid(status.percentage) {
                    Ok(sink) => {
                        info!(
                            "Created virtual UHID mouse battery at {}% (sleeping={})",
                            status.percentage, status.is_sleeping
                        );
                        self.uhid = Some(sink);
                        self.last_percentage = Some(status.percentage);
                    }
                    Err(e) => {
                        warn!("Failed creating UHID battery device: {}", e);
                    }
                }
            }
        } else if !self.config.stale_timeout.is_zero() {
            if let (Some(_), Some(last_at)) = (&self.uhid, self.last_packet_at) {
                if now.saturating_duration_since(last_at) >= self.config.stale_timeout {
                    info!(
                        "No wireless battery packets for {}s; removing virtual battery until mouse wakes",
                        self.config.stale_timeout.as_secs()
                    );
                    self.drop_uhid();
                }
            }
        }

        StepAction::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct MockSinkState {
        updates: Vec<u8>,
        alive: bool,
        dropped: bool,
    }

    struct MockSink(Rc<RefCell<MockSinkState>>);

    impl BatterySink for MockSink {
        fn set_percentage(&self, percentage: u8) -> Result<()> {
            self.0.borrow_mut().updates.push(percentage);
            Ok(())
        }
    }

    impl ManagedBatterySink for MockSink {
        fn is_alive(&self) -> bool {
            self.0.borrow().alive
        }
    }

    impl Drop for MockSink {
        fn drop(&mut self) {
            self.0.borrow_mut().dropped = true;
        }
    }

    struct MockHandle(Rc<RefCell<Vec<Result<Vec<u8>>>>>);

    impl StatusHandle for MockHandle {
        fn read_timeout(&self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
            let mut q = self.0.borrow_mut();
            if q.is_empty() {
                return Ok(0);
            }
            let next = q.remove(0)?;
            let len = next.len().min(buf.len());
            buf[..len].copy_from_slice(&next[..len]);
            Ok(len)
        }
    }

    struct MockBackend {
        devices: Rc<RefCell<Vec<HidDeviceInfo>>>,
        reads: Rc<RefCell<Vec<Result<Vec<u8>>>>>,
        created_sinks: Rc<RefCell<Vec<Rc<RefCell<MockSinkState>>>>>,
    }

    impl BatteryBackend for MockBackend {
        fn enumerate(&mut self) -> Result<Vec<HidDeviceInfo>> {
            Ok(self.devices.borrow().clone())
        }

        fn open_status(&mut self, _path: &CStr) -> Result<Box<dyn StatusHandle>> {
            Ok(Box::new(MockHandle(Rc::clone(&self.reads))))
        }

        fn create_uhid(&mut self, initial_percentage: u8) -> Result<Box<dyn ManagedBatterySink>> {
            let s = Rc::new(RefCell::new(MockSinkState {
                updates: vec![initial_percentage],
                alive: true,
                dropped: false,
            }));
            self.created_sinks.borrow_mut().push(Rc::clone(&s));
            Ok(Box::new(MockSink(s)))
        }
    }

    fn dev(pid: u16, iface: i32, usage_page: u16, path: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            vendor_id: VENDOR_ID,
            product_id: pid,
            interface_number: iface,
            usage_page,
            path: CString::new(path).unwrap(),
        }
    }

    #[test]
    fn creates_updates_and_tears_down_virtual_battery_across_wireless_and_wired() {
        let devices = Rc::new(RefCell::new(vec![dev(
            PRODUCT_ID_24G,
            2,
            STATUS_USAGE_PAGE,
            "/dev/hidraw3",
        )]));
        let reads = Rc::new(RefCell::new(vec![
            Ok(vec![0x03, 0x10, 0x50, 0x00, 0x04]), // ACK ignored
            Ok(vec![0x03, 0x10, 0x40, 0x01, 0x08]), // 80%
        ]));
        let sinks = Rc::new(RefCell::new(Vec::new()));

        let backend = MockBackend {
            devices: Rc::clone(&devices),
            reads: Rc::clone(&reads),
            created_sinks: Rc::clone(&sinks),
        };
        let mut monitor = BatteryMonitor::new(
            Box::new(backend),
            BatteryMonitorConfig {
                enum_interval: Duration::from_secs(2),
                read_timeout: Duration::from_millis(10),
                stale_timeout: Duration::from_secs(60),
            },
        );

        let t0 = Instant::now();
        monitor.step(t0);
        assert!(monitor.has_virtual_device());
        assert_eq!(monitor.current_percentage(), Some(80));
        assert_eq!(sinks.borrow()[0].borrow().updates, vec![80]);

        // Duplicate 80% does not emit redundant UHID_INPUT2
        reads.borrow_mut().push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x08]));
        monitor.step(t0 + Duration::from_secs(1));
        assert_eq!(sinks.borrow()[0].borrow().updates, vec![80]);

        // Drop to 60% emits update
        reads.borrow_mut().push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x06]));
        monitor.step(t0 + Duration::from_secs(2));
        assert_eq!(monitor.current_percentage(), Some(60));
        assert_eq!(sinks.borrow()[0].borrow().updates, vec![80, 60]);

        // Plugging wired X3 Max (201c) hides virtual battery
        devices
            .borrow_mut()
            .push(dev(PRODUCT_ID_WIRED_X3_MAX, 2, CONFIG_USAGE_PAGE, "/dev/hidraw10"));
        monitor.step(t0 + Duration::from_secs(4));
        assert!(!monitor.has_virtual_device());
        assert_eq!(monitor.current_percentage(), None);
        assert!(sinks.borrow()[0].borrow().dropped);
    }

    #[test]
    fn removes_virtual_battery_after_stale_timeout_and_recreates_on_wake() {
        let devices = Rc::new(RefCell::new(vec![dev(
            PRODUCT_ID_24G,
            2,
            STATUS_USAGE_PAGE,
            "/dev/hidraw3",
        )]));
        let reads = Rc::new(RefCell::new(vec![Ok(vec![0x03, 0x10, 0x40, 0x01, 0x05])]));
        let sinks = Rc::new(RefCell::new(Vec::new()));

        let mut monitor = BatteryMonitor::new(
            Box::new(MockBackend {
                devices: Rc::clone(&devices),
                reads: Rc::clone(&reads),
                created_sinks: Rc::clone(&sinks),
            }),
            BatteryMonitorConfig {
                enum_interval: Duration::from_secs(2),
                read_timeout: Duration::from_millis(10),
                stale_timeout: Duration::from_secs(30),
            },
        );

        let t0 = Instant::now();
        monitor.step(t0);
        assert!(monitor.has_virtual_device());

        // Silence for 31s removes the stale UHID device
        monitor.step(t0 + Duration::from_secs(31));
        assert!(!monitor.has_virtual_device());
        assert!(sinks.borrow()[0].borrow().dropped);

        // Mouse wakes and sends 40% -> creates fresh UHID device
        reads.borrow_mut().push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x04]));
        monitor.step(t0 + Duration::from_secs(32));
        assert!(monitor.has_virtual_device());
        assert_eq!(monitor.current_percentage(), Some(40));
        assert_eq!(sinks.borrow().len(), 2);
    }

    #[test]
    fn read_error_drops_stale_handle_without_panicking() {
        let devices = Rc::new(RefCell::new(vec![dev(
            PRODUCT_ID_24G,
            2,
            STATUS_USAGE_PAGE,
            "/dev/hidraw3",
        )]));
        let reads = Rc::new(RefCell::new(vec![
            Ok(vec![0x03, 0x10, 0x40, 0x01, 0x09]),
            Err(anyhow!("device disconnected")),
        ]));
        let sinks = Rc::new(RefCell::new(Vec::new()));

        let mut monitor = BatteryMonitor::new(
            Box::new(MockBackend {
                devices,
                reads,
                created_sinks: sinks,
            }),
            BatteryMonitorConfig::default(),
        );

        let t0 = Instant::now();
        monitor.step(t0);
        assert_eq!(monitor.current_percentage(), Some(90));
        assert!(monitor.status_handle.is_none(), "drain error should drop stale handle");

        let action = monitor.step(t0 + Duration::from_millis(500));
        assert_eq!(action, StepAction::Continue);
    }
}
