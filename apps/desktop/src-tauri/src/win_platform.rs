use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemResourceSnapshot {
    pub os_caption: String,
    pub os_build: u32,
    pub supports_per_app_audio_loopback: bool,
    pub main_process_private_mb: f64,
    pub main_process_working_set_mb: f64,
    pub webview_children_count: usize,
    pub webview_private_mb: f64,
    pub webview_working_set_mb: f64,
    pub total_private_mb: f64,
    pub total_working_set_mb: f64,
}

#[cfg(windows)]
pub fn measure_process_tree_resources() -> SystemResourceSnapshot {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    let (os_caption, os_build) = read_windows_version();
    let root_pid = unsafe { GetCurrentProcessId() };

    let mut children_by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    children_by_parent
                        .entry(entry.th32ParentProcessID)
                        .or_default()
                        .push(entry.th32ProcessID);
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }

    // BFS across entire descendant tree (captures every msedgewebview2.exe sub-process!)
    let mut tree_pids = HashSet::new();
    let mut queue = VecDeque::new();
    tree_pids.insert(root_pid);
    queue.push_back(root_pid);
    while let Some(cur) = queue.pop_front() {
        if let Some(kids) = children_by_parent.get(&cur) {
            for &kid in kids {
                if tree_pids.insert(kid) {
                    queue.push_back(kid);
                }
            }
        }
    }

    let query_pid_mem = |pid: u32| -> (f64, f64) {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
            if handle.is_null() {
                let h2 = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if h2.is_null() {
                    return (0.0, 0.0);
                }
                let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                let ok = K32GetProcessMemoryInfo(
                    h2,
                    &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                    counters.cb,
                );
                CloseHandle(h2);
                if ok != 0 {
                    let ws = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
                    let priv_mb = counters.PrivateUsage as f64 / (1024.0 * 1024.0);
                    return (priv_mb, ws);
                }
                return (0.0, 0.0);
            }
            let mut counters: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = K32GetProcessMemoryInfo(
                handle,
                &mut counters as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
                counters.cb,
            );
            CloseHandle(handle);
            if ok != 0 {
                let ws = counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
                let priv_mb = counters.PrivateUsage as f64 / (1024.0 * 1024.0);
                (priv_mb, ws)
            } else {
                (0.0, 0.0)
            }
        }
    };

    let (main_priv, main_ws) = query_pid_mem(root_pid);
    let mut child_priv = 0.0;
    let mut child_ws = 0.0;
    let mut child_count = 0usize;

    for pid in tree_pids {
        if pid == root_pid {
            continue;
        }
        let (p, w) = query_pid_mem(pid);
        if p > 0.0 || w > 0.0 {
            child_count += 1;
            child_priv += p;
            child_ws += w;
        }
    }

    SystemResourceSnapshot {
        os_caption,
        os_build,
        // Per-Process Audio Loopback (`AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`) requires Windows Build >= 20348
        supports_per_app_audio_loopback: os_build >= 20348,
        main_process_private_mb: (main_priv * 100.0).round() / 100.0,
        main_process_working_set_mb: (main_ws * 100.0).round() / 100.0,
        webview_children_count: child_count,
        webview_private_mb: (child_priv * 100.0).round() / 100.0,
        webview_working_set_mb: (child_ws * 100.0).round() / 100.0,
        total_private_mb: ((main_priv + child_priv) * 100.0).round() / 100.0,
        total_working_set_mb: ((main_ws + child_ws) * 100.0).round() / 100.0,
    }
}

#[cfg(windows)]
fn read_windows_version() -> (String, u32) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(nt) = hklm.open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") {
        let product: String = nt
            .get_value("ProductName")
            .unwrap_or_else(|_| "Windows".into());
        let build_str: String = nt
            .get_value("CurrentBuildNumber")
            .unwrap_or_else(|_| "19045".into());
        let build: u32 = build_str.parse().unwrap_or(19045);
        let caption = if build >= 22000 && product.contains("Windows 10") {
            product.replace("Windows 10", "Windows 11")
        } else {
            product
        };
        return (caption, build);
    }
    ("Windows".into(), 19045)
}

#[cfg(not(windows))]
pub fn measure_process_tree_resources() -> SystemResourceSnapshot {
    SystemResourceSnapshot {
        os_caption: std::env::consts::OS.to_string(),
        os_build: 0,
        supports_per_app_audio_loopback: false,
        main_process_private_mb: 0.0,
        main_process_working_set_mb: 0.0,
        webview_children_count: 0,
        webview_private_mb: 0.0,
        webview_working_set_mb: 0.0,
        total_private_mb: 0.0,
        total_working_set_mb: 0.0,
    }
}

#[cfg(windows)]
const AUTOSTART_REG_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(windows)]
const AUTOSTART_VAL_NAME: &str = "Oncord";

#[cfg(windows)]
pub fn is_windows_autostart_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(AUTOSTART_REG_PATH)
        .and_then(|k| k.get_value::<String, _>(AUTOSTART_VAL_NAME))
        .is_ok()
}

#[cfg(windows)]
pub fn set_windows_autostart_enabled(enabled: bool) -> Result<bool, String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(AUTOSTART_REG_PATH, KEY_SET_VALUE)
        .map_err(|e| format!("Không mở được Registry Run: {e}"))?;

    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // Boot silently in Mode A (< 40 MB RAM, 0 WebView2 windows) when starting with Windows!
        let cmd = format!("\"{}\" --minimal", exe.display());
        key.set_value(AUTOSTART_VAL_NAME, &cmd)
            .map_err(|e| format!("Không thể ghi khóa khởi động cùng Windows: {e}"))?;
        Ok(true)
    } else {
        let _ = key.delete_value(AUTOSTART_VAL_NAME);
        Ok(false)
    }
}

#[cfg(not(windows))]
pub fn is_windows_autostart_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_windows_autostart_enabled(_enabled: bool) -> Result<bool, String> {
    Ok(false)
}
