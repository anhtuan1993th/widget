//! Pure Win32 system metrics sampler (CPU, Thermal Zone temp, RAM, Disks, Network).
//! Zero external crates, zero WMI/COM overhead, runs on a low-priority background thread.

use std::ffi::c_void;
use std::mem::size_of;
use std::ops::RangeInclusive;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDriveStringsW,
};
use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const HISTORY_LEN: usize = 30;
pub const TEMP_RANGE: RangeInclusive<f32> = 15.0..=115.0;

const DISK_REFRESH: Duration = Duration::from_secs(10);
const TEMP_REFRESH: Duration = Duration::from_secs(2);
const DRIVE_FIXED: u32 = 3;
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

#[derive(Debug, Clone)]
pub struct DiskStats {
    pub mount: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub usage_percent: f32,
}

#[derive(Debug, Clone)]
pub struct SystemStats {
    pub cpu_usage: f32,
    pub cpu_temp: Option<f32>,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub ram_percent: f32,
    pub disks: Vec<DiskStats>,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    pub down_history: [f64; HISTORY_LEN],
    pub up_history: [f64; HISTORY_LEN],
}

impl Default for SystemStats {
    fn default() -> Self {
        Self {
            cpu_usage: 0.0,
            cpu_temp: None,
            ram_used_bytes: 0,
            ram_total_bytes: 0,
            ram_percent: 0.0,
            disks: Vec::new(),
            net_rx_bps: 0.0,
            net_tx_bps: 0.0,
            down_history: [0.0; HISTORY_LEN],
            up_history: [0.0; HISTORY_LEN],
        }
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps < 1024.0 * 1024.0 {
        let kb = bps / 1024.0;
        if kb < 10.0 {
            format!("{kb:.1} KB/s")
        } else {
            format!("{kb:.0} KB/s")
        }
    } else if bps < 1024.0 * 1024.0 * 1024.0 {
        let mb = bps / (1024.0 * 1024.0);
        format!("{mb:.1} MB/s")
    } else {
        let gb = bps / (1024.0 * 1024.0 * 1024.0);
        format!("{gb:.2} GB/s")
    }
}

pub fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 100.0 {
        format!("{gb:.0}")
    } else {
        format!("{gb:.1}")
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[inline]
fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn read_system_times() -> Option<(u64, u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    Some((ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user)))
}

pub fn read_ram() -> (u64, u64, f32) {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_err() {
        return (0, 0, 0.0);
    }
    let total = mem.ullTotalPhys;
    let used = total.saturating_sub(mem.ullAvailPhys);
    let pct = if total > 0 {
        (used as f64 / total as f64 * 100.0) as f32
    } else {
        0.0
    };
    (used, total, pct)
}

pub fn read_disks() -> Vec<DiskStats> {
    let mut buf = [0u16; 512];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i < len {
        let end = buf[i..len].iter().position(|&c| c == 0).map(|p| i + p).unwrap_or(len);
        if end == i {
            break;
        }
        let drive_ptr = PCWSTR(buf[i..=end].as_ptr());
        if unsafe { GetDriveTypeW(drive_ptr) } == DRIVE_FIXED {
            let mut total = 0u64;
            let mut free = 0u64;
            if unsafe { GetDiskFreeSpaceExW(drive_ptr, None, Some(&mut total), Some(&mut free)) }.is_ok()
                && total > 0
            {
                let used = total.saturating_sub(free);
                let mount = String::from_utf16_lossy(&buf[i..end])
                    .trim_end_matches('\\')
                    .to_string();
                out.push(DiskStats {
                    mount,
                    used_bytes: used,
                    total_bytes: total,
                    usage_percent: (used as f64 / total as f64 * 100.0) as f32,
                });
            }
        }
        i = end + 1;
    }
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out
}

pub fn read_network_octets() -> Option<(u64, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = null_mut();
    let err = unsafe { GetIfTable2(&mut table) };
    if err.0 != 0 || table.is_null() {
        return None;
    }

    let (mut hw_rx, mut hw_tx, mut hw_count) = (0u64, 0u64, 0usize);
    let (mut fb_rx, mut fb_tx) = (0u64, 0u64);

    unsafe {
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
        for row in rows {
            if row.OperStatus != IfOperStatusUp || row.Type == IF_TYPE_LOOPBACK {
                continue;
            }
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            let is_hardware = (flags & 0x01) != 0;
            let is_filter = (flags & 0x02) != 0;
            if is_filter {
                continue;
            }
            if is_hardware {
                hw_rx = hw_rx.saturating_add(row.InOctets);
                hw_tx = hw_tx.saturating_add(row.OutOctets);
                hw_count += 1;
            } else if row.Type != IF_TYPE_TUNNEL {
                fb_rx = fb_rx.saturating_add(row.InOctets);
                fb_tx = fb_tx.saturating_add(row.OutOctets);
            }
        }
        FreeMibTable(table as *const c_void);
    }

    if hw_count > 0 {
        Some((hw_rx, hw_tx))
    } else {
        Some((fb_rx, fb_tx))
    }
}

/// Reads ACPI thermal zone temperature via Windows PDH counters (no admin rights required).
pub struct ThermalZone {
    query: PDH_HQUERY,
    high_res: Option<PDH_HCOUNTER>,
    standard: Option<PDH_HCOUNTER>,
}

unsafe impl Send for ThermalZone {}

impl ThermalZone {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != ERROR_SUCCESS.0 {
            return None;
        }

        let hi_path = wide(r"\Thermal Zone Information(*)\High Precision Temperature");
        let mut hi_counter = PDH_HCOUNTER::default();
        let high_res = if unsafe {
            PdhAddEnglishCounterW(query, PCWSTR(hi_path.as_ptr()), 0, &mut hi_counter)
        } == ERROR_SUCCESS.0
        {
            Some(hi_counter)
        } else {
            None
        };

        let std_path = wide(r"\Thermal Zone Information(*)\Temperature");
        let mut std_counter = PDH_HCOUNTER::default();
        let standard = if unsafe {
            PdhAddEnglishCounterW(query, PCWSTR(std_path.as_ptr()), 0, &mut std_counter)
        } == ERROR_SUCCESS.0
        {
            Some(std_counter)
        } else {
            None
        };

        if high_res.is_none() && standard.is_none() {
            unsafe { PdhCloseQuery(query) };
            return None;
        }

        Some(Self {
            query,
            high_res,
            standard,
        })
    }

    fn read_counter(counter: PDH_HCOUNTER, tenths_kelvin: bool) -> Option<f32> {
        let (mut size, mut count) = (0u32, 0u32);
        let status = unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
        };
        if status != PDH_MORE_DATA || size == 0 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(items),
            )
        } != ERROR_SUCCESS.0
        {
            return None;
        }
        unsafe { std::slice::from_raw_parts(items, count as usize) }
            .iter()
            .filter(|it| it.FmtValue.CStatus == ERROR_SUCCESS.0)
            .map(|it| {
                let raw = unsafe { it.FmtValue.Anonymous.doubleValue };
                let c = if tenths_kelvin {
                    raw / 10.0 - 273.15
                } else {
                    raw - 273.15
                };
                c as f32
            })
            .filter(|t| TEMP_RANGE.contains(t))
            .reduce(f32::max)
    }

    pub fn read_celsius(&self) -> Option<f32> {
        if unsafe { PdhCollectQueryData(self.query) } != ERROR_SUCCESS.0 {
            return None;
        }
        if let Some(c) = self.high_res {
            if let Some(t) = Self::read_counter(c, true) {
                return Some(t);
            }
        }
        if let Some(c) = self.standard {
            if let Some(t) = Self::read_counter(c, false) {
                return Some(t);
            }
        }
        None
    }
}

impl Drop for ThermalZone {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

struct Sampler {
    prev_times: Option<(u64, u64, u64)>,
    prev_net: Option<(u64, u64, Instant)>,
    thermal: Option<ThermalZone>,
    last_disk: Option<Instant>,
    last_temp: Option<Instant>,
    stats: SystemStats,
}

impl Sampler {
    fn new() -> Self {
        Self {
            prev_times: read_system_times(),
            prev_net: read_network_octets().map(|(rx, tx)| (rx, tx, Instant::now())),
            thermal: ThermalZone::open(),
            last_disk: None,
            last_temp: None,
            stats: SystemStats::default(),
        }
    }

    fn sample(&mut self) -> SystemStats {
        // CPU usage from GetSystemTimes delta
        if let Some((idle, kernel, user)) = read_system_times() {
            if let Some((p_idle, p_kernel, p_user)) = self.prev_times {
                let total = kernel.saturating_sub(p_kernel).saturating_add(user.saturating_sub(p_user));
                if total > 0 {
                    let idle_diff = idle.saturating_sub(p_idle);
                    let busy = total.saturating_sub(idle_diff);
                    self.stats.cpu_usage = ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
                }
            }
            self.prev_times = Some((idle, kernel, user));
        }

        // RAM
        let (ram_used, ram_total, ram_pct) = read_ram();
        self.stats.ram_used_bytes = ram_used;
        self.stats.ram_total_bytes = ram_total;
        self.stats.ram_percent = ram_pct;

        // Disks (every 10s)
        if self.last_disk.is_none_or(|t| t.elapsed() >= DISK_REFRESH) {
            self.stats.disks = read_disks();
            self.last_disk = Some(Instant::now());
        }

        // CPU temperature (every 2s)
        if self.last_temp.is_none_or(|t| t.elapsed() >= TEMP_REFRESH) {
            if let Some(ref tz) = self.thermal {
                self.stats.cpu_temp = tz.read_celsius();
            }
            self.last_temp = Some(Instant::now());
        }

        // Network speed
        if let Some((rx, tx)) = read_network_octets() {
            let now = Instant::now();
            if let Some((p_rx, p_tx, p_time)) = self.prev_net {
                let elapsed = now.duration_since(p_time).as_secs_f64();
                if elapsed >= 0.1 {
                    let rx_bps = rx.saturating_sub(p_rx) as f64 / elapsed;
                    let tx_bps = tx.saturating_sub(p_tx) as f64 / elapsed;
                    self.stats.net_rx_bps = rx_bps;
                    self.stats.net_tx_bps = tx_bps;
                    self.stats.down_history.rotate_left(1);
                    self.stats.down_history[HISTORY_LEN - 1] = rx_bps;
                    self.stats.up_history.rotate_left(1);
                    self.stats.up_history[HISTORY_LEN - 1] = tx_bps;
                    self.prev_net = Some((rx, tx, now));
                }
            } else {
                self.prev_net = Some((rx, tx, now));
            }
        }

        self.stats.clone()
    }
}

pub fn start_sampler(
    hwnd_raw: isize,
    msg_id: u32,
    shared: Arc<Mutex<SystemStats>>,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        unsafe {
            let mut prev_mode = Default::default();
            let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut prev_mode));
        }

        let mut sampler = Sampler::new();
        // Quick 250ms warm-up so initial paint shows real CPU usage right away.
        thread::sleep(Duration::from_millis(250));
        if !stop.load(Ordering::Relaxed) {
            let snapshot = sampler.sample();
            if let Ok(mut guard) = shared.lock() {
                *guard = snapshot;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd_raw as *mut c_void)), msg_id, WPARAM(0), LPARAM(0));
            }
        }

        while !stop.load(Ordering::Relaxed) {
            for _ in 0..10 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            let snapshot = sampler.sample();
            if let Ok(mut guard) = shared.lock() {
                *guard = snapshot;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd_raw as *mut c_void)), msg_id, WPARAM(0), LPARAM(0));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_zone_does_not_panic() {
        if let Some(tz) = ThermalZone::open() {
            if let Some(c) = tz.read_celsius() {
                assert!(TEMP_RANGE.contains(&c));
            }
        }
    }

    #[test]
    fn reads_ram_and_disks() {
        let (used, total, pct) = read_ram();
        assert!(total > 0);
        assert!(used <= total);
        assert!((0.0..=100.0).contains(&pct));

        let disks = read_disks();
        assert!(!disks.is_empty());
        assert!(disks.iter().any(|d| d.mount.eq_ignore_ascii_case("C:")));
    }

    #[test]
    fn formats_speeds() {
        assert_eq!(format_speed(512.0), "0.5 KB/s");
        assert_eq!(format_speed(15.0 * 1024.0), "15 KB/s");
        assert_eq!(format_speed(2.4 * 1024.0 * 1024.0), "2.4 MB/s");
    }
}
