//! One-shot Bluetooth audio requests. The driver accepts a request before the
//! link changes, so the caller must still check the device's connection state.
use crate::util::take;
use std::collections::HashSet;
use windows::core::{Result, GUID, HSTRING};
use windows::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::System::Com::{StructuredStorage::PropVariantToGUID, *};

fn container_id(device: &IMMDevice) -> Option<GUID> {
    let key = PROPERTYKEY { fmtid: DEVPKEY_Device_ContainerId.fmtid, pid: DEVPKEY_Device_ContainerId.pid };
    unsafe {
        let value = device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&key).ok()?;
        PropVariantToGUID(&value).ok()
    }
}

fn bluetooth_bus(instance: &str) -> bool {
    let Some((bus, _)) = instance.split_once('\\') else { return false };
    ["BTHENUM", "BTHHFENUM", "BTHLEDEVICE", "BTHLE"].iter().any(|s| bus.eq_ignore_ascii_case(s))
}

// MMDevice identifiers are opaque. Check the adapter's PnP instance instead.
fn bluetooth_filter(adapter: &IMMDevice) -> Result<bool> {
    let key = PROPERTYKEY { fmtid: DEVPKEY_Device_InstanceId.fmtid, pid: DEVPKEY_Device_InstanceId.pid };
    unsafe { Ok(bluetooth_bus(&adapter.OpenPropertyStore(STGM_READ)?.GetValue(&key)?.to_string())) }
}

// An endpoint's sole connector leads to the adapter's KS filter. A headset
// can have distinct stereo and hands-free filters, shared by several endpoints.
fn filter(endpoint: &IMMDevice) -> Result<String> {
    unsafe {
        let topology: IDeviceTopology = endpoint.Activate(CLSCTX_ALL, None)?;
        topology.GetConnector(0)?.GetDeviceIdConnectedTo().map(take)
    }
}

fn request(connect: bool) -> KSIDENTIFIER {
    let id = if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let property = KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: id.0 as u32, Flags: KSPROPERTY_TYPE_GET };
    KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: property } }
}

pub(crate) fn set_connected(container: GUID, connect: bool) -> bool {
    // Neither an empty ID nor the computer's own container identifies a peripheral.
    if container == GUID::zeroed() || container == GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff) {
        return false;
    }
    unsafe {
        let Ok(devices) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return false };
        let states = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0);
        let Ok(all) = devices.EnumAudioEndpoints(eAll, states) else { return false };
        let mut seen = HashSet::new();
        let mut accepted = false;
        let property = request(connect);
        for i in 0..all.GetCount().unwrap_or(0) {
            let Ok(endpoint) = all.Item(i) else { continue };
            let Ok(id) = filter(&endpoint) else { continue };
            if seen.contains(&id) {
                continue;
            }
            let Ok(adapter) = devices.GetDevice(&HSTRING::from(&id)) else { continue };
            if !bluetooth_filter(&adapter).unwrap_or(false) || container_id(&adapter).or_else(|| container_id(&endpoint)) != Some(container) {
                continue;
            }
            let Ok(control) = adapter.Activate::<IKsControl>(CLSCTX_ALL, None) else { continue };
            seen.insert(id);
            let mut returned = 0;
            accepted |= control.KsProperty(&property, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut returned).is_ok();
        }
        accepted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bluetooth_filters() {
        assert!(bluetooth_bus(r"bthenum\device"));
        assert!(bluetooth_bus(r"BTHHFENUM\handsfree"));
        assert!(!bluetooth_bus(r"USB\BTHENUM"));
        assert!(!bluetooth_bus(r"BTHENUMOTHER\device"));
    }

    #[test]
    fn one_shot_properties_are_get_requests() {
        for (connect, expected) in [(true, KSPROPERTY_ONESHOT_RECONNECT), (false, KSPROPERTY_ONESHOT_DISCONNECT)] {
            let property = unsafe { request(connect).Anonymous.Anonymous };
            assert_eq!(property.Set, KSPROPSETID_BtAudio);
            assert_eq!(property.Flags, KSPROPERTY_TYPE_GET);
            assert_eq!(property.Id, expected.0 as u32);
        }
    }
}
