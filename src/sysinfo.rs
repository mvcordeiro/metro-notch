//! Light-weight live system stats for the Controls page: CPU, RAM, disk, network and GPU
//! (PDH, best effort), plus Bluetooth / Wi-Fi radio state via Windows.Devices.Radios.
//! Nothing here runs on its own: the Controls page calls `Sampler::sample` once a second
//! only while it is visible.
use windows::core::{w, PCWSTR};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Default, Clone)]
pub struct Stats {
    pub cpu: f32, // 0..1
    pub ram: f32, // 0..1
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub disk: f32, // 0..1 used
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub gpu: Option<f32>, // 0..1
    pub down_bps: f64,
    pub up_bps: f64,
}

struct Gpu {
    q: usize,
    c: usize,
}

impl Gpu {
    fn open() -> Option<Gpu> {
        unsafe {
            let mut q = Default::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let mut c = Default::default();
            if PdhAddEnglishCounterW(q, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut c)
                != 0
            {
                let _ = PdhCloseQuery(q);
                return None;
            }
            let _ = PdhCollectQueryData(q);
            Some(Gpu {
                q: q.0 as usize,
                c: c.0 as usize,
            })
        }
    }

    /// Max over engine types (3D, Compute, Copy, VideoDecode...) of the per-type sum, like Task Manager.
    fn read(&self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(PDH_HQUERY(self.q as _)) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let st = PdhGetFormattedCounterArrayW(
                PDH_HCOUNTER(self.c as _),
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            );
            if st != 0x800007D2 || size == 0 {
                return None;
            }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let p = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                PDH_HCOUNTER(self.c as _),
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(p),
            ) != 0
            {
                return None;
            }
            let mut sums: Vec<(String, f64)> = Vec::new();
            for it in std::slice::from_raw_parts(p, count as usize) {
                let name = it.szName.to_string().unwrap_or_default();
                let ty = name.split("engtype_").nth(1).unwrap_or("").to_string();
                let v = it.FmtValue.Anonymous.doubleValue;
                match sums.iter_mut().find(|(t, _)| *t == ty) {
                    Some(e) => e.1 += v,
                    None => sums.push((ty, v)),
                }
            }
            Some((sums.iter().map(|s| s.1).fold(0.0, f64::max) / 100.0).clamp(0.0, 1.0) as f32)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(PDH_HQUERY(self.q as _));
        }
    }
}

pub struct Sampler {
    last_cpu: Option<(u64, u64)>, // (idle, total)
    last_net: Option<(std::time::Instant, u64, u64)>,
    gpu: Option<Gpu>,
    gpu_next: Option<Gpu>,
    gpu_failed: bool,
    n: u32,
    gpu_last: Option<f32>,
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

impl Sampler {
    pub fn new() -> Sampler {
        Sampler {
            last_cpu: None,
            last_net: None,
            gpu: None,
            gpu_next: None,
            gpu_failed: false,
            n: 0,
            gpu_last: None,
        }
    }

    fn cpu(&mut self) -> f32 {
        let (mut i, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)) }.is_err() {
            return 0.0;
        }
        let (idle, total) = (ft(i), ft(k) + ft(u)); // kernel time includes idle
        let r = match self.last_cpu {
            Some((pi, pt)) if total > pt => 1.0 - (idle - pi) as f32 / (total - pt) as f32,
            _ => 0.0,
        };
        self.last_cpu = Some((idle, total));
        r.clamp(0.0, 1.0)
    }

    fn net(&mut self) -> (f64, f64) {
        let (mut rx, mut tx) = (0u64, 0u64);
        unsafe {
            let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut t).0 == 0 && !t.is_null() {
                let rows =
                    std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
                for r in rows {
                    let hw = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                    if hw && r.OperStatus.0 == 1 && r.Type != 24 && r.Type != 131 {
                        rx += r.InOctets;
                        tx += r.OutOctets;
                    }
                }
                FreeMibTable(t as _);
            }
        }
        let now = std::time::Instant::now();
        let r = match self.last_net {
            Some((t0, prx, ptx)) => {
                let dt = now.duration_since(t0).as_secs_f64().max(0.2);
                (
                    rx.saturating_sub(prx) as f64 / dt,
                    tx.saturating_sub(ptx) as f64 / dt,
                )
            }
            None => (0.0, 0.0),
        };
        self.last_net = Some((now, rx, tx));
        r
    }

    fn gpu(&mut self) -> Option<f32> {
        if self.gpu_failed {
            return None;
        }
        // Re-expand the wildcard every ~15 s so new processes' engines show up; the fresh query is primed one tick early.
        if self.gpu.is_none() {
            match Gpu::open() {
                Some(g) => self.gpu = Some(g),
                None => {
                    self.gpu_failed = true;
                    return None;
                }
            }
            return None;
        }
        if self.n % 15 == 14 {
            self.gpu_next = Gpu::open();
        } else if self.n % 15 == 0 {
            if let Some(g) = self.gpu_next.take() {
                self.gpu = Some(g);
            }
        }
        // PDH GPU enumeration is the heaviest call here: read every other tick and reuse the value.
        if self.n % 2 == 0 {
            self.gpu_last = self.gpu.as_ref().and_then(|g| g.read());
        }
        self.gpu_last
    }

    pub fn sample(&mut self) -> Stats {
        self.n = self.n.wrapping_add(1);
        let mut s = Stats {
            cpu: self.cpu(),
            ..Default::default()
        };
        unsafe {
            let mut m = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                s.ram_total_gb = m.ullTotalPhys as f32 / 1073741824.0;
                s.ram_used_gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1073741824.0;
                s.ram = m.dwMemoryLoad as f32 / 100.0;
            }
            let (mut free, mut total) = (0u64, 0u64);
            let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            let drive_root: Vec<u16> = format!("{}\\", sys_drive.trim_end_matches('\\'))
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            if GetDiskFreeSpaceExW(
                PCWSTR(drive_root.as_ptr()),
                None,
                Some(&mut total),
                Some(&mut free),
            )
            .is_ok()
                && total > 0
            {
                s.disk_total_gb = total as f32 / 1073741824.0;
                s.disk_used_gb = (total - free) as f32 / 1073741824.0;
                s.disk = (total - free) as f32 / total as f32;
            }
        }
        let (d, u) = self.net();
        s.down_bps = d;
        s.up_bps = u;
        s.gpu = self.gpu();
        s
    }
}

/// "1.2 MB/s" style rate.
pub fn rate(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1} MB/s", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.0} B/s", bps)
    }
}

// ---- radios: -1 unavailable, 0 off, 1 on ----
fn radios() -> windows::core::Result<Vec<Radio>> {
    if Radio::RequestAccessAsync()?.join()? != RadioAccessStatus::Allowed {
        return Ok(vec![]);
    }
    Ok(Radio::GetRadiosAsync()?.join()?.into_iter().collect())
}

pub fn radio_states() -> (i32, i32) {
    let (mut bt, mut wf) = (-1, -1);
    for r in radios().unwrap_or_default() {
        let v = if r.State().ok() == Some(RadioState::On) {
            1
        } else {
            0
        };
        match r.Kind() {
            Ok(RadioKind::Bluetooth) => bt = bt.max(v),
            Ok(RadioKind::WiFi) => wf = wf.max(v),
            _ => {}
        }
    }
    (bt, wf)
}

pub fn toggle_radio(bluetooth: bool) {
    let want = if bluetooth {
        RadioKind::Bluetooth
    } else {
        RadioKind::WiFi
    };
    for r in radios().unwrap_or_default() {
        if r.Kind().ok() == Some(want) {
            let on = r.State().ok() == Some(RadioState::On);
            if let Ok(op) = r.SetStateAsync(if on { RadioState::Off } else { RadioState::On }) {
                let _ = op.join();
            }
        }
    }
}

const POWER_EFFICIENCY: windows::core::GUID =
    windows::core::GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);

fn on_battery() -> Option<windows::Win32::System::Power::SYSTEM_POWER_STATUS> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status).ok()? };
    (status.ACLineStatus == 0 && status.BatteryFlag & 128 == 0).then_some(status)
}

fn overlay_api<T: Copy>(name: windows::core::PCSTR, call: impl FnOnce(T) -> bool) -> Option<bool> {
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    unsafe {
        let library =
            LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let result =
            GetProcAddress(library, name).map(|proc| call(std::mem::transmute_copy(&proc)));
        let _ = FreeLibrary(library);
        result
    }
}

pub fn energy_saver() -> i32 {
    if let Some(status) = on_battery() {
        return i32::from(status.SystemStatusFlag != 0);
    }
    type Read = unsafe extern "system" fn(*mut windows::core::GUID) -> u32;
    let mut scheme = windows::core::GUID::zeroed();
    match overlay_api::<Read>(
        windows::core::s!("PowerGetEffectiveOverlayScheme"),
        |read| unsafe { read(&mut scheme) == 0 },
    ) {
        Some(true) => i32::from(scheme == POWER_EFFICIENCY),
        _ => -1,
    }
}

pub fn set_energy_saver(enable: bool) -> bool {
    if on_battery().is_some() {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let powercfg = |args: &[&str]| {
            std::process::Command::new("powercfg.exe")
                .args(args)
                .creation_flags(CREATE_NO_WINDOW.0)
                .output()
                .is_ok_and(|result| result.status.success())
        };
        let threshold = if enable { "100" } else { "0" };
        return powercfg(&[
            "/setdcvalueindex",
            "SCHEME_CURRENT",
            "SUB_ENERGYSAVER",
            "ESBATTTHRESHOLD",
            threshold,
        ]) && powercfg(&["/setactive", "SCHEME_CURRENT"]);
    }
    type Write = unsafe extern "system" fn(windows::core::GUID) -> u32;
    let scheme = if enable {
        POWER_EFFICIENCY
    } else {
        windows::core::GUID::zeroed()
    };
    overlay_api::<Write>(
        windows::core::s!("PowerSetActiveOverlayScheme"),
        |write| unsafe { write(scheme) == 0 },
    ) == Some(true)
}
