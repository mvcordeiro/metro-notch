use std::ptr::{self, NonNull};

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;

struct Client(HANDLE);

impl Client {
    fn open() -> Result<Self, u32> {
        let mut handle = HANDLE::default();
        status(unsafe { WlanOpenHandle(2, None, &mut 0, &mut handle) })?;
        Ok(Self(handle))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

struct Allocation<T>(NonNull<T>);

impl<T> Drop for Allocation<T> {
    fn drop(&mut self) {
        unsafe { WlanFreeMemory(self.0.as_ptr().cast()) };
    }
}

#[derive(Clone)]
pub struct Network {
    interface: GUID,
    entry: WLAN_AVAILABLE_NETWORK,
}

impl Network {
    pub fn name(&self) -> String {
        String::from_utf8_lossy(self.ssid()).into_owned()
    }

    fn ssid(&self) -> &[u8] {
        let ssid = &self.entry.dot11Ssid;
        &ssid.ucSSID[..(ssid.uSSIDLength as usize).min(ssid.ucSSID.len())]
    }

    pub fn connected(&self) -> bool {
        self.entry.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0
    }

    pub fn signal(&self) -> i32 {
        self.entry.wlanSignalQuality.min(100) as i32
    }

    fn saved(&self) -> bool {
        self.entry.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0
    }

    pub fn needs_password(&self) -> bool {
        !self.saved() && self.entry.bSecurityEnabled.as_bool()
    }

    pub fn supported(&self) -> bool {
        self.connected()
            || (self.entry.bNetworkConnectable.as_bool()
                && (!self.needs_password() || self.security().is_some()))
    }

    fn security(&self) -> Option<&'static str> {
        match (
            self.entry.dot11DefaultAuthAlgorithm,
            self.entry.dot11DefaultCipherAlgorithm,
        ) {
            (DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP) => Some("WPA2PSK"),
            (DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_CCMP) => Some("WPA3SAE"),
            _ => None,
        }
    }

    pub fn change(&self, password: &str) -> Result<(), u32> {
        let client = Client::open()?;
        if self.connected() {
            return status(unsafe { WlanDisconnect(client.0, &self.interface, None) });
        }

        let mut ssid = self.entry.dot11Ssid;
        let mut parameters = WLAN_CONNECTION_PARAMETERS {
            pDot11Ssid: &mut ssid,
            dot11BssType: self.entry.dot11BssType,
            wlanConnectionMode: wlan_connection_mode_discovery_unsecure,
            ..Default::default()
        };
        if self.saved() {
            parameters.wlanConnectionMode = wlan_connection_mode_profile;
            parameters.strProfile = PCWSTR(self.entry.strProfileName.as_ptr());
        } else if self.needs_password() {
            let security = self.security().ok_or(50u32)?;
            let xml = profile_xml(self.ssid(), security, password).ok_or(87u32)?;
            let mut profile = wide(&xml);
            parameters.wlanConnectionMode = wlan_connection_mode_temporary_profile;
            parameters.strProfile = PCWSTR(profile.as_ptr());
            let code = unsafe { WlanConnect(client.0, &self.interface, &parameters, None) };
            profile.fill(0);
            return status(code);
        }
        status(unsafe { WlanConnect(client.0, &self.interface, &parameters, None) })
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn profile_xml(ssid: &[u8], security: &str, password: &str) -> Option<String> {
    if !(8..=63).contains(&password.len()) || password.chars().any(char::is_control) {
        return None;
    }
    let hex: String = ssid.iter().map(|b| format!("{b:02X}")).collect();
    let key = password
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Some(format!(
        r#"<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1"><name>Notch-{hex}</name><SSIDConfig><SSID><hex>{hex}</hex></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>manual</connectionMode><MSM><security><authEncryption><authentication>{security}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{key}</keyMaterial></sharedKey></security></MSM></WLANProfile>"#
    ))
}

fn dedup_networks(mut result: Vec<Network>) -> Vec<Network> {
    result.sort_by_key(|network| {
        (
            std::cmp::Reverse(network.connected()),
            std::cmp::Reverse(network.saved()),
            std::cmp::Reverse(network.signal()),
        )
    });
    let mut seen = std::collections::HashSet::<(u128, Vec<u8>)>::new();
    result.retain(|network| seen.insert((network.interface.to_u128(), network.ssid().to_vec())));
    result
}

pub fn networks() -> Result<Vec<Network>, u32> {
    let client = Client::open()?;
    let mut interfaces = ptr::null_mut();
    status(unsafe { WlanEnumInterfaces(client.0, None, &mut interfaces) })?;
    let interfaces = Allocation(NonNull::new(interfaces).ok_or(13u32)?);
    let interfaces = interfaces.0.as_ptr();
    let rows = unsafe {
        std::slice::from_raw_parts(
            ptr::addr_of!((*interfaces).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(),
            (*interfaces).dwNumberOfItems as usize,
        )
    };
    let mut result = Vec::new();
    let mut failure = None;
    for interface in rows {
        let mut list = ptr::null_mut();
        let guid = interface.InterfaceGuid;
        let code = unsafe { WlanGetAvailableNetworkList(client.0, &guid, 0, None, &mut list) };
        if code != 0 {
            failure = Some(code);
            continue;
        }
        let list = Allocation(NonNull::new(list).ok_or(13u32)?);
        let list = list.0.as_ptr();
        let entries = unsafe {
            std::slice::from_raw_parts(
                ptr::addr_of!((*list).Network).cast::<WLAN_AVAILABLE_NETWORK>(),
                (*list).dwNumberOfItems as usize,
            )
        };
        result.extend(
            entries
                .iter()
                .filter(|entry| entry.dot11Ssid.uSSIDLength > 0)
                .map(|entry| Network {
                    interface: guid,
                    entry: *entry,
                }),
        );
    }
    if result.is_empty() {
        if let Some(code) = failure {
            return Err(code);
        }
    }
    Ok(dedup_networks(result))
}

fn status(code: u32) -> Result<(), u32> {
    if code == 0 {
        Ok(())
    } else {
        Err(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_encode_raw_ssid_and_escape_keys() {
        let xml = profile_xml(b"\xff<&", "WPA2PSK", "pass<&>word").unwrap();
        assert!(xml.contains("<hex>FF3C26</hex>"));
        assert!(xml.contains("<keyMaterial>pass&lt;&amp;&gt;word</keyMaterial>"));
        assert!(profile_xml(b"ssid", "WPA2PSK", "short").is_none());
        assert!(profile_xml(b"ssid", "WPA2PSK", "abc\x00defg").is_none());
    }

    #[test]
    fn dedup_keeps_connected_entry_per_ssid() {
        let mk = |name: &[u8], flags: u32, signal: u32| {
            let mut entry = WLAN_AVAILABLE_NETWORK::default();
            entry.dot11Ssid.uSSIDLength = name.len() as u32;
            entry.dot11Ssid.ucSSID[..name.len()].copy_from_slice(name);
            entry.dwFlags = flags;
            entry.wlanSignalQuality = signal;
            Network {
                interface: GUID::zeroed(),
                entry,
            }
        };
        let rows = dedup_networks(vec![
            mk(b"OfficeWiFi", 0, 95),
            mk(
                b"OfficeWiFi",
                WLAN_AVAILABLE_NETWORK_CONNECTED | WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
                88,
            ),
            mk(b"Guest", 0, 70),
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name(), "OfficeWiFi");
        assert!(rows[0].connected());
        assert_eq!(rows[1].name(), "Guest");
    }
}
