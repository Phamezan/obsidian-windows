use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::Instant;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, ShellExecuteW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

pub const HISTORY_LEN: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortCol {
    Name,
    Cpu,
    Ram,
    Gpu,
    Vram,
}

#[derive(Clone)]
pub struct ProcessRow {
    pub name: String,
    pub exe_path: String,
    pub pids: Vec<u32>,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    pub gpu_pct: f32,
    pub vram_bytes: u64,
}

#[derive(Clone)]
pub struct RawSnapshot {
    pub cpu_pct: f32,
    pub cpu_cores: u32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_pct: f32,
    pub gpu_pct: f32,
    pub vram_used_gb: f32,
    pub total_processes: usize,
    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
    pub flat_rows: Vec<ProcessRow>,
}

pub struct SystemSnapshot {
    pub cpu_pct: f32,
    pub cpu_cores: u32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_pct: f32,
    pub gpu_pct: f32,
    pub vram_used_gb: f32,
    pub total_processes: usize,
    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
    pub rows: Vec<ProcessRow>,
}

impl RawSnapshot {
    pub fn empty_instant() -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut ms);
        }
        let ram_total_gb = ms.ullTotalPhys as f32 / (1024.0 * 1024.0 * 1024.0);
        let ram_used_gb =
            (ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys)) as f32 / (1024.0 * 1024.0 * 1024.0);
        let ram_pct = ms.dwMemoryLoad as f32;

        let mut ram_history = VecDeque::from(vec![0.0; HISTORY_LEN]);
        if let Some(last) = ram_history.back_mut() {
            *last = ram_pct;
        }

        Self {
            cpu_pct: 0.0,
            cpu_cores: si.dwNumberOfProcessors.max(1),
            ram_used_gb,
            ram_total_gb,
            ram_pct,
            gpu_pct: 0.0,
            vram_used_gb: 0.0,
            total_processes: 0,
            cpu_history: VecDeque::from(vec![0.0; HISTORY_LEN]),
            ram_history,
            gpu_history: VecDeque::from(vec![0.0; HISTORY_LEN]),
            flat_rows: Vec::new(),
        }
    }

    pub fn build_view(&self, grouped: bool, filter: &str, sort_col: SortCol, sort_desc: bool) -> SystemSnapshot {
        let mut rows: Vec<ProcessRow> = if grouped {
            let mut map: HashMap<String, ProcessRow> = HashMap::new();
            for r in &self.flat_rows {
                let key = r.name.to_ascii_lowercase();
                if let Some(existing) = map.get_mut(&key) {
                    existing.cpu_pct = (existing.cpu_pct + r.cpu_pct).min(100.0);
                    existing.ram_bytes = existing.ram_bytes.saturating_add(r.ram_bytes);
                    existing.gpu_pct = (existing.gpu_pct + r.gpu_pct).min(100.0);
                    existing.vram_bytes = existing.vram_bytes.saturating_add(r.vram_bytes);
                    existing.pids.extend_from_slice(&r.pids);
                    if existing.exe_path.is_empty() && !r.exe_path.is_empty() {
                        existing.exe_path = r.exe_path.clone();
                    }
                } else {
                    map.insert(key, r.clone());
                }
            }
            map.into_values().collect()
        } else {
            self.flat_rows.clone()
        };

        let f_low = filter.trim().to_ascii_lowercase();
        if !f_low.is_empty() {
            rows.retain(|r| {
                r.name.to_ascii_lowercase().contains(&f_low)
                    || r.pids.iter().any(|p| p.to_string().contains(&f_low))
            });
        }

        rows.sort_by(|a, b| {
            let ord = match sort_col {
                SortCol::Name => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
                SortCol::Cpu => a
                    .cpu_pct
                    .total_cmp(&b.cpu_pct)
                    .then_with(|| a.ram_bytes.cmp(&b.ram_bytes)),
                SortCol::Ram => a
                    .ram_bytes
                    .cmp(&b.ram_bytes)
                    .then_with(|| a.cpu_pct.total_cmp(&b.cpu_pct)),
                SortCol::Gpu => a
                    .gpu_pct
                    .total_cmp(&b.gpu_pct)
                    .then_with(|| a.vram_bytes.cmp(&b.vram_bytes)),
                SortCol::Vram => a
                    .vram_bytes
                    .cmp(&b.vram_bytes)
                    .then_with(|| a.gpu_pct.total_cmp(&b.gpu_pct)),
            };
            if sort_desc { ord.reverse() } else { ord }
        });

        SystemSnapshot {
            cpu_pct: self.cpu_pct,
            cpu_cores: self.cpu_cores,
            ram_used_gb: self.ram_used_gb,
            ram_total_gb: self.ram_total_gb,
            ram_pct: self.ram_pct,
            gpu_pct: self.gpu_pct,
            vram_used_gb: self.vram_used_gb,
            total_processes: self.total_processes,
            cpu_history: self.cpu_history.clone(),
            ram_history: self.ram_history.clone(),
            gpu_history: self.gpu_history.clone(),
            rows,
        }
    }
}

pub struct SystemMonitor {
    num_cores: u32,
    prev_sys_idle: u64,
    prev_sys_kernel: u64,
    prev_sys_user: u64,
    prev_proc_times: HashMap<u32, u64>,
    prev_sample_instant: Option<Instant>,
    exe_cache: HashMap<u32, String>,

    pdh_initialized: bool,
    pdh_query: isize,
    pdh_gpu_util: isize,
    pdh_gpu_vram: isize,

    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
}

impl SystemMonitor {
    /// Fast constructor (0ms PDH overhead — PDH GPU counters initialize lazily on background thread).
    pub fn new_fast() -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let num_cores = si.dwNumberOfProcessors.max(1);

        let (idle, kernel, user) = read_system_times();
        Self {
            num_cores,
            prev_sys_idle: idle,
            prev_sys_kernel: kernel,
            prev_sys_user: user,
            prev_proc_times: HashMap::new(),
            prev_sample_instant: Some(Instant::now()),
            exe_cache: HashMap::new(),
            pdh_initialized: false,
            pdh_query: 0,
            pdh_gpu_util: 0,
            pdh_gpu_vram: 0,
            cpu_history: VecDeque::from(vec![0.0; HISTORY_LEN]),
            ram_history: VecDeque::from(vec![0.0; HISTORY_LEN]),
            gpu_history: VecDeque::from(vec![0.0; HISTORY_LEN]),
        }
    }

    pub fn init_gpu_pdh(&mut self) {
        if self.pdh_initialized {
            return;
        }
        self.pdh_initialized = true;
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut self.pdh_query) == 0 {
                let _ = PdhAddEnglishCounterW(
                    self.pdh_query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut self.pdh_gpu_util,
                );
                let _ = PdhAddEnglishCounterW(
                    self.pdh_query,
                    w!("\\GPU Process Memory(*)\\Dedicated Usage"),
                    0,
                    &mut self.pdh_gpu_vram,
                );
                let _ = PdhCollectQueryData(self.pdh_query);
            }
        }
    }

    pub fn sample_raw(&mut self, include_gpu: bool) -> RawSnapshot {
        let now = Instant::now();
        let elapsed_100ns = self
            .prev_sample_instant
            .map(|t| (now.duration_since(t).as_secs_f64() * 10_000_000.0).max(1.0))
            .unwrap_or(10_000_000.0);
        self.prev_sample_instant = Some(now);

        let (idle, kernel, user) = read_system_times();
        let d_idle = idle.saturating_sub(self.prev_sys_idle);
        let d_kernel = kernel.saturating_sub(self.prev_sys_kernel);
        let d_user = user.saturating_sub(self.prev_sys_user);
        self.prev_sys_idle = idle;
        self.prev_sys_kernel = kernel;
        self.prev_sys_user = user;

        let d_total = d_kernel.saturating_add(d_user);
        let cpu_pct = if d_total > 0 {
            (((d_total.saturating_sub(d_idle)) as f64 / d_total as f64) * 100.0)
                .clamp(0.0, 100.0) as f32
        } else {
            0.0
        };

        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut ms);
        }
        let ram_total_gb = ms.ullTotalPhys as f32 / (1024.0 * 1024.0 * 1024.0);
        let ram_used_gb =
            (ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys)) as f32 / (1024.0 * 1024.0 * 1024.0);
        let ram_pct = ms.dwMemoryLoad as f32;

        let (gpu_pct, pid_gpu, pid_vram, total_vram_bytes) = if include_gpu {
            self.sample_gpu_pdh()
        } else {
            (0.0, HashMap::new(), HashMap::new(), 0)
        };
        let vram_used_gb = total_vram_bytes as f32 / (1024.0 * 1024.0 * 1024.0);

        push_history(&mut self.cpu_history, cpu_pct);
        push_history(&mut self.ram_history, ram_pct);
        push_history(&mut self.gpu_history, gpu_pct);

        let raw_procs = enum_raw_processes();
        let total_processes = raw_procs.len();
        let mut next_proc_times = HashMap::with_capacity(raw_procs.len());
        let mut next_exe_cache = HashMap::with_capacity(raw_procs.len());
        let mut flat_rows = Vec::with_capacity(raw_procs.len());

        for (pid, raw_name) in raw_procs {
            if pid == 0 || pid == 4 {
                continue;
            }

            let mut cpu = 0.0f32;
            let mut ram = 0u64;
            let mut exe = self.exe_cache.remove(&pid).unwrap_or_default();

            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    if let Some(t) = read_handle_cpu_100ns(h) {
                        if let Some(&prev_t) = self.prev_proc_times.get(&pid) {
                            let dt = t.saturating_sub(prev_t) as f64;
                            cpu = ((dt / (elapsed_100ns * self.num_cores as f64)) * 100.0)
                                .clamp(0.0, 100.0) as f32;
                        }
                        next_proc_times.insert(pid, t);
                    }

                    ram = read_handle_private_ws(h);

                    if exe.is_empty() {
                        exe = read_handle_exe_path(h);
                    }
                    let _ = CloseHandle(h);
                }
            }

            if !exe.is_empty() {
                next_exe_cache.insert(pid, exe.clone());
            }

            let display_name = clean_proc_name(&raw_name);
            let gpu = pid_gpu.get(&pid).copied().unwrap_or(0.0);
            let vram = pid_vram.get(&pid).copied().unwrap_or(0);

            flat_rows.push(ProcessRow {
                name: display_name,
                exe_path: exe,
                pids: vec![pid],
                cpu_pct: cpu,
                ram_bytes: ram,
                gpu_pct: gpu,
                vram_bytes: vram,
            });
        }

        self.prev_proc_times = next_proc_times;
        self.exe_cache = next_exe_cache;

        RawSnapshot {
            cpu_pct,
            cpu_cores: self.num_cores,
            ram_used_gb,
            ram_total_gb,
            ram_pct,
            gpu_pct,
            vram_used_gb,
            total_processes,
            cpu_history: self.cpu_history.clone(),
            ram_history: self.ram_history.clone(),
            gpu_history: self.gpu_history.clone(),
            flat_rows,
        }
    }

    fn sample_gpu_pdh(&self) -> (f32, HashMap<u32, f32>, HashMap<u32, u64>, u64) {
        let mut pid_gpu: HashMap<u32, f32> = HashMap::new();
        let mut pid_vram: HashMap<u32, u64> = HashMap::new();
        let mut engine_totals: HashMap<String, f64> = HashMap::new();
        let mut total_vram: u64 = 0;

        if self.pdh_query == 0 {
            return (0.0, pid_gpu, pid_vram, 0);
        }

        unsafe {
            if PdhCollectQueryData(self.pdh_query) != 0 {
                return (0.0, pid_gpu, pid_vram, 0);
            }

            if self.pdh_gpu_util != 0 {
                for (inst, val) in read_pdh_double_array(self.pdh_gpu_util) {
                    if val <= 0.0 || !val.is_finite() {
                        continue;
                    }
                    if let Some(pid) = parse_pdh_pid(&inst) {
                        let e = pid_gpu.entry(pid).or_insert(0.0);
                        *e = (*e + val as f32).min(100.0);
                    }
                    if let Some(eng_key) = parse_pdh_engine_key(&inst) {
                        *engine_totals.entry(eng_key).or_insert(0.0) += val;
                    }
                }
            }

            if self.pdh_gpu_vram != 0 {
                for (inst, val) in read_pdh_double_array(self.pdh_gpu_vram) {
                    if val <= 0.0 || !val.is_finite() {
                        continue;
                    }
                    let bytes = val as u64;
                    total_vram = total_vram.saturating_add(bytes);
                    if let Some(pid) = parse_pdh_pid(&inst) {
                        *pid_vram.entry(pid).or_insert(0) += bytes;
                    }
                }
            }
        }

        let total_gpu = engine_totals
            .into_values()
            .fold(0.0f64, f64::max)
            .clamp(0.0, 100.0) as f32;

        (total_gpu, pid_gpu, pid_vram, total_vram)
    }
}

impl Drop for SystemMonitor {
    fn drop(&mut self) {
        if self.pdh_query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.pdh_query);
            }
        }
    }
}

unsafe fn read_pdh_double_array(counter: isize) -> Vec<(String, f64)> {
    let mut buf_size = 0u32;
    let mut item_count = 0u32;
    let status = PdhGetFormattedCounterArrayW(
        counter,
        PDH_FMT_DOUBLE,
        &mut buf_size,
        &mut item_count,
        None,
    );
    if status != PDH_MORE_DATA || buf_size == 0 || item_count == 0 {
        return Vec::new();
    }

    let mut raw_buf = vec![0u8; buf_size as usize];
    let items_ptr = raw_buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
    if PdhGetFormattedCounterArrayW(
        counter,
        PDH_FMT_DOUBLE,
        &mut buf_size,
        &mut item_count,
        Some(items_ptr),
    ) != 0
    {
        return Vec::new();
    }

    let slice = std::slice::from_raw_parts(items_ptr, item_count as usize);
    let mut out = Vec::with_capacity(slice.len());
    for item in slice {
        if item.FmtValue.CStatus == 0 && !item.szName.is_null() {
            let name = item.szName.to_string().unwrap_or_default();
            let val = item.FmtValue.Anonymous.doubleValue;
            out.push((name, val));
        }
    }
    out
}

fn parse_pdh_pid(instance: &str) -> Option<u32> {
    let rest = instance.strip_prefix("pid_")?;
    let end = rest.find('_').unwrap_or(rest.len());
    rest[..end].parse::<u32>().ok()
}

fn parse_pdh_engine_key(instance: &str) -> Option<String> {
    let idx = instance.find("_luid_")?;
    Some(instance[idx + 1..].to_string())
}

fn push_history(q: &mut VecDeque<f32>, val: f32) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(val);
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn read_system_times() -> (u64, u64, u64) {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
    }
    (ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user))
}

unsafe fn read_handle_cpu_100ns(h: HANDLE) -> Option<u64> {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if GetProcessTimes(h, &mut create, &mut exit, &mut kernel, &mut user).is_ok() {
        Some(ft_to_u64(kernel).saturating_add(ft_to_u64(user)))
    } else {
        None
    }
}

unsafe fn read_handle_private_ws(h: HANDLE) -> u64 {
    let mut pmc2 = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    if K32GetProcessMemoryInfo(
        h,
        &mut pmc2 as *mut PROCESS_MEMORY_COUNTERS_EX2 as *mut PROCESS_MEMORY_COUNTERS,
        pmc2.cb,
    )
    .as_bool()
    {
        if pmc2.PrivateWorkingSetSize > 0 {
            return pmc2.PrivateWorkingSetSize as u64;
        }
        if pmc2.PrivateUsage > 0 {
            return pmc2.PrivateUsage as u64;
        }
        return pmc2.WorkingSetSize as u64;
    }
    0
}

unsafe fn read_handle_exe_path(h: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok()
        && len > 0
    {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn enum_raw_processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                out.push((pe.th32ProcessID, name));
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn clean_proc_name(raw: &str) -> String {
    let stem = Path::new(raw)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(raw);
    if stem.eq_ignore_ascii_case("explorer") {
        return "File Explorer".to_string();
    }
    if stem.eq_ignore_ascii_case("WindowsTerminal") {
        return "Terminal".to_string();
    }
    if stem.eq_ignore_ascii_case("Code") {
        return "VS Code".to_string();
    }
    let mut chars = stem.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => raw.to_string(),
    }
}

pub fn extract_small_icon(exe_path: &str) -> Option<HICON> {
    if exe_path.is_empty() {
        return None;
    }
    let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sfi = SHFILEINFOW::default();
    unsafe {
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        );
        if res != 0 && !sfi.hIcon.0.is_null() {
            Some(sfi.hIcon)
        } else {
            None
        }
    }
}

pub fn destroy_hicon(icon: HICON) {
    unsafe {
        if !icon.0.is_null() {
            let _ = DestroyIcon(icon);
        }
    }
}

pub fn end_task(pids: &[u32]) {
    unsafe {
        for &pid in pids {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
}

pub fn open_file_location(exe_path: &str) {
    if exe_path.is_empty() {
        return;
    }
    let args: Vec<u16> = format!("/select,\"{}\"\0", exe_path)
        .encode_utf16()
        .collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_windows_taskmgr() {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("taskmgr.exe"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
