//! Bluetooth association endpoints. Keep discovery and pairing off the network
//! worker so a Windows consent dialog never stalls Wi-Fi or the quick panel.
use crate::net::{Cmd, Net};
use crate::util::thread;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothDeviceId, BluetoothLEDevice, GenericAttributeProfile::GattSession};
use windows::Devices::Enumeration::*;
use windows::Foundation::{IReference, TypedEventHandler};
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::{Ioctl::FILE_DEVICE_BLUETOOTH, IO::DeviceIoControl};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtAction {
    Pair,
    Connect,
    Disconnect,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bluetooth {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    pub container: Option<GUID>,
    pub address: Option<u64>,
    pub le: bool,
}

impl Bluetooth {
    pub fn action(&self) -> BtAction {
        if !self.paired {
            BtAction::Pair
        } else if self.connected {
            BtAction::Disconnect
        } else {
            BtAction::Connect
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.id == other.id || self.container.is_some() && self.container == other.container || self.address.is_some() && self.address == other.address
    }
}

const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
const CONTAINER: &HSTRING = h!("System.Devices.Aep.ContainerId");
const ADDRESS: &HSTRING = h!("System.Devices.Aep.DeviceAddress");
const BATTERY: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
const AEP: DeviceInformationKind = DeviceInformationKind::AssociationEndpoint;

fn properties() -> windows_collections::IIterable<HSTRING> {
    vec![CONNECTED.clone(), CONTAINER.clone(), ADDRESS.clone()].into()
}

fn address(s: &str) -> Option<u64> {
    let digits = s.replace([':', '-'], "");
    if digits.len() != 12 {
        return None;
    }
    u64::from_str_radix(&digits, 16).ok().filter(|n| *n != 0 && *n != 0xffff_ffff_ffff)
}

fn container(d: &DeviceInformation, key: &HSTRING) -> Option<GUID> {
    let id = d.Properties().ok()?.Lookup(key).ok()?.cast::<IReference<GUID>>().ok()?.Value().ok()?;
    (id != GUID::zeroed() && id != GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff)).then_some(id)
}

fn connected(d: &DeviceInformation) -> Option<bool> {
    d.Properties().ok()?.Lookup(CONNECTED).ok()?.cast::<IReference<bool>>().ok()?.Value().ok()
}

fn device(d: &DeviceInformation, le: bool, paired: bool) -> Option<Bluetooth> {
    let name = d.Name().ok()?.to_string();
    let id = d.Id().ok()?.to_string();
    if name.trim().is_empty() || id.is_empty() {
        return None;
    }
    let addr = d.Properties().ok()?.Lookup(ADDRESS).ok().and_then(|v| v.cast::<IReference<HSTRING>>().ok()?.Value().ok());
    Some(Bluetooth { id, name, le, paired, container: container(d, CONTAINER), address: addr.and_then(|s| address(&s.to_string())), connected: paired && connected(d).unwrap_or(false), battery: None })
}

fn list(paired: &[Bluetooth], nearby: &[Bluetooth]) -> Vec<Bluetooth> {
    let mut rows: Vec<Bluetooth> = Vec::new();
    for d in paired.iter().chain(nearby) {
        if let Some(existing) = rows.iter_mut().find(|old| old.same(d)) {
            if d.paired && d.connected && !existing.connected {
                *existing = d.clone();
            }
        } else {
            rows.push(d.clone());
        }
    }
    rows.sort_by_cached_key(|d| (!d.paired, !d.connected, d.name.to_lowercase(), d.id.clone()));
    rows
}

fn paired() -> Vec<Bluetooth> {
    let mut rows = vec![];
    for (le, selector) in [(false, BluetoothDevice::GetDeviceSelectorFromPairingState(true)), (true, BluetoothLEDevice::GetDeviceSelectorFromPairingState(true))] {
        let Ok(all) = selector.and_then(|s| DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&s, &properties(), AEP)?.join()) else { continue };
        rows.extend(all.into_iter().filter_map(|d| device(&d, le, true)));
    }
    if rows.iter().any(|d| d.connected) {
        let key = h!("System.Devices.ContainerId");
        let props: windows_collections::IIterable<HSTRING> = vec![BATTERY.clone(), key.clone()].into();
        if let Ok(all) =
            DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(h!("System.Devices.DeviceInstanceId:~<\"BTH\""), &props, DeviceInformationKind::Device).and_then(|op| op.join())
        {
            for dev in all {
                let Some(level) = dev.Properties().ok().and_then(|p| p.Lookup(BATTERY).ok()?.cast::<IReference<u8>>().ok()?.Value().ok()) else { continue };
                let id = container(&dev, key);
                let name = dev.Name().unwrap_or_default().to_string();
                if let Some(row) = rows.iter_mut().find(|row| row.connected && if id.is_some() && row.container.is_some() { id == row.container } else { name.starts_with(&row.name) }) {
                    row.battery = Some(level.min(100));
                }
            }
        }
    }
    rows
}

enum Change {
    Add(DeviceInformation, bool),
    Edit(DeviceInformationUpdate),
    Remove(String),
    Stop,
}

fn watcher(le: bool, tx: &Sender<Change>) -> Result<DeviceWatcher> {
    let query = if le { BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)? } else { BluetoothDevice::GetDeviceSelectorFromPairingState(false)? };
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&query, &properties(), AEP)?;
    let add = tx.clone();
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
        if let Some(d) = d.cloned() {
            let _ = add.send(Change::Add(d, le));
        }
        Ok(())
    }))?;
    let edit = tx.clone();
    w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, d| {
        if let Some(d) = d.cloned() {
            let _ = edit.send(Change::Edit(d));
        }
        Ok(())
    }))?;
    let remove = tx.clone();
    w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, d| {
        if let Some(d) = d.as_ref() {
            let _ = remove.send(Change::Remove(d.Id()?.to_string()));
        }
        Ok(())
    }))?;
    w.Start()?;
    Ok(w)
}

fn discover(generation: u64, net: Sender<Cmd>) -> Sender<Change> {
    let (tx, rx) = channel();
    let events = tx.clone();
    thread("bluetooth discovery", move || {
        let watchers: Vec<_> = [false, true].into_iter().filter_map(|le| watcher(le, &events).ok()).collect();
        let mut found = HashMap::new();
        let mut last = vec![];
        let start = Instant::now();
        let mut sent = start;
        while !watchers.is_empty() && start.elapsed() < Duration::from_secs(20) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Change::Stop) => break,
                Ok(Change::Add(d, le)) => {
                    if let Ok(id) = d.Id() {
                        found.insert(id.to_string(), (d, le));
                    }
                }
                Ok(Change::Edit(change)) => {
                    if let Some((d, _)) = found.get(&change.Id().unwrap_or_default().to_string()) {
                        let _ = d.Update(&change);
                    }
                }
                Ok(Change::Remove(id)) => {
                    found.remove(&id);
                }
                Err(_) => {}
            }
            if sent.elapsed() < Duration::from_millis(200) {
                continue;
            }
            sent = Instant::now();
            let rows: Vec<_> = found
                .values()
                .filter_map(|(d, le)| {
                    let pairing = d.Pairing().ok()?;
                    if pairing.IsPaired().ok()? || !pairing.CanPair().ok()? {
                        return None;
                    }
                    device(d, *le, false)
                })
                .collect();
            if last != rows {
                last = rows.clone();
                if net.send(Cmd::BluetoothUpdate(Update::Nearby(generation, rows))).is_err() {
                    break;
                }
            }
        }
        for w in watchers {
            let _ = w.Stop();
        }
        let _ = net.send(Cmd::BluetoothUpdate(Update::Stopped(generation)));
    });
    tx
}

// An explicit disconnect must not forget the pairing or disable a driver.
// bthioctl.h defines IOCTL_BTH_DISCONNECT_DEVICE with an eight-byte BTH_ADDR.
fn disconnect_classic(address: u64) -> bool {
    const DISCONNECT: u32 = (FILE_DEVICE_BLUETOOTH << 16) | (3 << 2);
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = HANDLE::default();
    unsafe {
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else { return false };
        let mut ok = false;
        loop {
            let mut info = BLUETOOTH_DEVICE_INFO { dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
            info.Address.Anonymous.ullLong = address;
            if BluetoothGetDeviceInfo(Some(radio), &mut info) == 0 && info.fConnected.as_bool() && info.Address.Anonymous.ullLong == address {
                let mut bytes = 0;
                ok = DeviceIoControl(radio, DISCONNECT, Some((&address as *const u64).cast()), 8, None, 0, Some(&mut bytes), None).is_ok();
            }
            let _ = CloseHandle(radio);
            if ok || BluetoothFindNextRadio(find, &mut radio).is_err() {
                break;
            }
        }
        let _ = BluetoothFindRadioClose(find);
        ok
    }
}

fn current(id: &str) -> Result<DeviceInformation> {
    DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(&HSTRING::from(id), &properties(), AEP)?.join()
}

fn release(session: &GattSession) {
    let _ = session.SetMaintainConnection(false);
    let _ = session.Close();
}

fn perform(d: &Bluetooth, action: BtAction, held: Option<GattSession>, wake: impl FnOnce()) -> Result<Option<GattSession>> {
    let dev = current(&d.id)?;
    let pairing = dev.Pairing()?;
    if action == BtAction::Pair {
        if !pairing.IsPaired()? {
            let result = pairing.PairAsync()?.join()?.Status()?;
            if !matches!(result, DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired) {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
        }
        return Ok(None);
    }
    let connect = action == BtAction::Connect;
    let fail = windows::Win32::Foundation::E_FAIL;
    if !pairing.IsPaired()? {
        return Err(fail.into());
    }
    if !connect {
        if let Some(session) = &held {
            release(session);
        }
    }
    if connected(&dev) == Some(connect) {
        return Ok(None);
    }
    let mut session = None;
    let audio = d.container.is_some_and(|id| crate::bt_audio::set_connected(id, connect));
    if !audio && connect && d.le {
        let id = BluetoothDeviceId::FromId(&HSTRING::from(&d.id))?;
        let gatt = GattSession::FromDeviceIdAsync(&id)?.join()?;
        if !gatt.CanMaintainConnection()? {
            return Err(fail.into());
        }
        gatt.SetMaintainConnection(true)?;
        session = Some(gatt);
    } else if !audio && connect {
        wake();
    } else if !audio && held.is_none() && !d.le {
        if let Some(addr) = d.address {
            disconnect_classic(addr);
        }
    }
    // Driver acceptance only starts the operation. Never flip the UI optimistically.
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(500));
        if current(&d.id).ok().as_ref().and_then(connected) == Some(connect) {
            return Ok(session);
        }
    }
    if let Some(gatt) = session {
        release(&gatt);
    }
    Err(fail.into())
}

#[derive(Clone, Debug)]
pub enum Update {
    Nearby(u64, Vec<Bluetooth>),
    Stopped(u64),
    Paired(u64, Vec<Bluetooth>),
    Wake(u64),
    Done(u64, bool, Option<GattSession>),
}

#[derive(Default)]
pub(crate) struct Controller {
    scan: u64,
    read: u64,
    operation: u64,
    watching: Option<Sender<Change>>,
    sessions: HashMap<String, GattSession>,
    nearby: Vec<Bluetooth>,
    paired: Vec<Bluetooth>,
}

impl Controller {
    pub fn stop(&mut self, net: &mut Net) {
        self.scan += 1;
        if let Some(stop) = self.watching.take() {
            let _ = stop.send(Change::Stop);
        }
        net.bt_scanning = false;
        self.nearby.clear();
        net.devices.retain(|d| d.paired);
    }
    pub fn off(&mut self, net: &mut Net) {
        self.stop(net);
        self.read += 1;
        self.operation += 1;
        for (_, session) in self.sessions.drain() {
            release(&session);
        }
        self.paired.clear();
        net.devices.clear();
        net.bt_busy = None;
        net.bt_error = None;
        net.bt_wake = None;
    }
    pub fn discover(&mut self, net: &mut Net, tx: &Sender<Cmd>) {
        self.stop(net);
        net.bt_scanning = true;
        net.bt_error = None;
        net.bt_wake = None;
        self.watching = Some(discover(self.scan, tx.clone()));
    }
    pub fn refresh(&mut self, tx: &Sender<Cmd>) {
        self.read += 1;
        let read = self.read;
        let tx = tx.clone();
        thread("bluetooth paired", move || {
            let _ = tx.send(Cmd::BluetoothUpdate(Update::Paired(read, paired())));
        });
    }
    pub fn perform(&mut self, net: &mut Net, tx: &Sender<Cmd>, id: String, action: BtAction) {
        if net.bluetooth != Some(true) || net.bt_busy.is_some() {
            return;
        }
        let Some(d) = net.devices.iter().find(|d| d.id == id && d.action() == action).cloned() else { return };
        self.operation += 1;
        let op = self.operation;
        net.bt_busy = Some((id.clone(), action));
        net.bt_error = None;
        net.bt_wake = None;
        let held = self.sessions.remove(&id);
        let tx = tx.clone();
        thread("bluetooth action", move || {
            let result = perform(&d, action, held, || {
                let _ = tx.send(Cmd::BluetoothUpdate(Update::Wake(op)));
            });
            let _ = tx.send(Cmd::BluetoothUpdate(Update::Done(op, result.is_ok(), result.ok().flatten())));
        });
    }
    pub fn update(&mut self, net: &mut Net, tx: &Sender<Cmd>, event: Update) {
        match event {
            Update::Nearby(scan, v) if scan == self.scan => self.nearby = v,
            Update::Stopped(scan) if scan == self.scan => {
                net.bt_scanning = false;
                self.watching = None;
            }
            Update::Paired(read, v) if read == self.read => self.paired = v,
            Update::Wake(op) if op == self.operation => net.bt_wake = net.bt_busy.as_ref().map(|x| x.0.clone()),
            Update::Done(op, ok, session) => {
                if op != self.operation || net.bt_busy.is_none() {
                    if let Some(s) = session {
                        release(&s);
                    }
                    return;
                }
                let Some((id, action)) = net.bt_busy.take() else { return };
                if let Some(s) = session {
                    self.sessions.insert(id.clone(), s);
                }
                if ok {
                    net.bt_wake = None;
                    if action == BtAction::Pair {
                        self.nearby.retain(|d| d.id != id);
                    } else if let Some(d) = self.paired.iter_mut().find(|d| d.id == id) {
                        d.connected = action == BtAction::Connect;
                    }
                }
                net.bt_error = (!ok).then_some(id);
                self.refresh(tx);
            }
            _ => return,
        }
        net.devices = list(&self.paired, &self.nearby);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: &str, addr: u64) -> Bluetooth {
        Bluetooth { id: id.into(), name: "Headphones".into(), address: Some(addr), ..Default::default() }
    }
    #[test]
    fn preserves_namesakes_and_prefers_connected_endpoint() {
        let mut a = row("a", 1);
        a.paired = true;
        a.container = Some(GUID::from_u128(1));
        let b = Bluetooth { id: "b".into(), le: true, connected: true, address: Some(2), ..a.clone() };
        assert_eq!(list(&[a, b.clone()], &[row("duplicate", 2), row("other", 3)]), vec![b, row("other", 3)]);
    }
    #[test]
    fn validates_radio_addresses() {
        assert_eq!(address("AA:01:02:03:04:05"), Some(0xaa0102030405));
        for s in ["", "00", "000000000000", "FFFFFFFFFFFF", "XX0000000000"] {
            assert_eq!(address(s), None);
        }
    }
    #[test]
    fn ignores_stale_click_and_late_results() {
        let mut c = Controller::default();
        let mut n = Net { bluetooth: Some(true), devices: vec![row("a", 1)], ..Default::default() };
        let (tx, _rx) = channel();
        c.perform(&mut n, &tx, "a".into(), BtAction::Disconnect);
        assert!(n.bt_busy.is_none());
        c.stop(&mut n);
        c.update(&mut n, &tx, Update::Nearby(0, vec![row("a", 1)]));
        assert!(n.devices.is_empty());
        n.bt_busy = Some(("a".into(), BtAction::Pair));
        c.off(&mut n);
        c.update(&mut n, &tx, Update::Done(0, false, None));
        c.update(&mut n, &tx, Update::Paired(0, vec![row("b", 2)]));
        assert!(n.devices.is_empty() && n.bt_busy.is_none() && n.bt_error.is_none());
    }
}
