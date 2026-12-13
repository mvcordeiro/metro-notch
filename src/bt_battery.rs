use std::collections::HashMap;

use windows::core::{w, Interface, GUID, HSTRING};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Foundation::IPropertyValue;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;

const BATTERY_LEVEL: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

pub struct Peripheral {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

struct PresentDevices(HDEVINFO);

impl Drop for PresentDevices {
    fn drop(&mut self) {
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

impl PresentDevices {
    fn property<const N: usize>(
        &self,
        device: &SP_DEVINFO_DATA,
        key: &DEVPROPKEY,
        expected: DEVPROPTYPE,
    ) -> Option<[u8; N]> {
        let mut actual = DEVPROPTYPE::default();
        let mut buffer = [0; N];
        let mut len = 0;
        unsafe {
            SetupDiGetDevicePropertyW(
                self.0,
                device,
                key,
                &mut actual,
                Some(&mut buffer),
                Some(&mut len),
                0,
            )
            .ok()?;
        }
        (actual == expected && len as usize == N).then_some(buffer)
    }
}

fn battery_levels() -> HashMap<GUID, u8> {
    let mut levels = HashMap::new();
    for enumerator in [w!("BTHENUM"), w!("BTHLE"), w!("BTHLEDEVICE")] {
        let Ok(handle) = (unsafe {
            SetupDiGetClassDevsW(None, enumerator, None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
        }) else {
            continue;
        };
        let devices = PresentDevices(handle);
        for index in 0.. {
            let mut device = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(handle, index, &mut device) }.is_err() {
                break;
            }
            let percent = devices
                .property::<1>(&device, &BATTERY_LEVEL, DEVPROP_TYPE_BYTE)
                .map(|b| u32::from(b[0]))
                .or_else(|| {
                    devices
                        .property(&device, &BATTERY_LEVEL, DEVPROP_TYPE_UINT32)
                        .map(u32::from_le_bytes)
                });
            let Some(percent) = percent.and_then(valid_percent) else {
                continue;
            };
            let Some(bytes) =
                devices.property::<16>(&device, &DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID)
            else {
                continue;
            };
            let container = unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<GUID>()) };
            levels
                .entry(container)
                .and_modify(|value: &mut u8| *value = (*value).min(percent))
                .or_insert(percent);
        }
    }
    levels
}

fn valid_percent(value: u32) -> Option<u8> {
    (value <= 100).then_some(value as u8)
}

pub fn paired() -> windows::core::Result<Vec<Peripheral>> {
    let connected = HSTRING::from("System.Devices.Aep.IsConnected");
    let container = HSTRING::from("System.Devices.Aep.ContainerId");
    let properties =
        windows_collections::IIterable::from(vec![connected.clone(), container.clone()]);
    let selectors = [
        BluetoothDevice::GetDeviceSelectorFromPairingState(true),
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
    ];
    let mut peripherals = HashMap::<String, Peripheral>::new();
    let mut any_query_succeeded = false;
    let batteries = battery_levels();
    for selector in selectors {
        let query = selector.and_then(|selector| {
            DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &selector,
                &properties,
                DeviceInformationKind::AssociationEndpoint,
            )?
            .join()
        });
        let Ok(devices) = query else { continue };
        any_query_succeeded = true;
        for device in devices {
            let props = device.Properties()?;
            let connected = props
                .Lookup(&connected)
                .and_then(|v| v.cast::<IPropertyValue>())
                .and_then(|v| v.GetBoolean())
                .unwrap_or(false);
            let container = props
                .Lookup(&container)
                .and_then(|v| v.cast::<IPropertyValue>())
                .and_then(|v| v.GetGuid())
                .ok()
                .filter(|id| *id != GUID::zeroed());
            let name = device.Name()?.to_string();
            if name.trim().is_empty() {
                continue;
            }
            let key = match container {
                Some(id) => format!("{id:?}"),
                None => device.Id()?.to_string(),
            };
            let battery = container.and_then(|id| batteries.get(&id).copied());
            peripherals
                .entry(key)
                .and_modify(|old| old.connected |= connected)
                .or_insert(Peripheral {
                    name,
                    connected,
                    battery,
                });
        }
    }
    if !any_query_succeeded {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x80004005_u32 as i32,
        )));
    }
    let mut devices: Vec<_> = peripherals.into_values().collect();
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_discharged_devices_but_omits_unknown_levels() {
        assert_eq!(valid_percent(0), Some(0));
        assert_eq!(valid_percent(100), Some(100));
        assert_eq!(valid_percent(255), None);
        assert_eq!(valid_percent(256), None);
    }
}
