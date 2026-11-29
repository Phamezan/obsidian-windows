//! Startup apps: the same sources and on/off state that Windows Task Manager uses.

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME, MAX_PATH};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartup, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellExecuteExW,
    ShellLink, KF_FLAG_DEFAULT, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const PACKAGED: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
const APPROVED_LEN: usize = 12;

// Windows.ApplicationModel.StartupTaskState
const TASK_DISABLED_BY_USER: u32 = 1;
const TASK_ENABLED: u32 = 2;
const TASK_DISABLED_BY_POLICY: u32 = 3;
const TASK_ENABLED_BY_POLICY: u32 = 4;

pub const ELEVATED_ARG: &str = "--startup-set";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    CommonFolder,
    Packaged,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::UserRun => "User",
            Source::MachineRun | Source::MachineRun32 => "System",
            Source::UserFolder => "Folder",
            Source::CommonFolder => "All users",
            Source::Packaged => "Store",
        }
    }

    /// Machine-wide state lives in HKLM, which only an administrator can write.
    pub fn needs_admin(self) -> bool {
        matches!(self, Source::MachineRun | Source::MachineRun32 | Source::CommonFolder)
    }

    fn approved_key(self) -> (HKEY, String) {
        let root = if self.needs_admin() { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        let leaf = match self {
            Source::MachineRun32 => "Run32",
            Source::UserFolder | Source::CommonFolder => "StartupFolder",
            _ => "Run",
        };
        (root, format!(r"{APPROVED}\{leaf}"))
    }
}

#[derive(Clone, Debug)]
pub struct StartupEntry {
    pub source: Source,
    /// Registry value name, shortcut file name, or `family\task` for a packaged app.
    pub name: String,
    pub title: String,
    pub exe_path: String,
    pub enabled: bool,
    /// Controlled by group policy.
    pub locked: bool,
}

impl StartupEntry {
    pub fn id(&self) -> String {
        format!("{:?}|{}", self.source, self.name)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ---------- registry ----------

struct Key(HKEY);

impl Key {
    fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = HKEY::default();
        let status = unsafe { RegOpenKeyExW(root, PCWSTR(wide(path).as_ptr()), 0, KEY_READ, &mut key) };
        (status == ERROR_SUCCESS).then_some(Key(key))
    }

    fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 256];
        loop {
            let mut len = buf.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(self.0, out.len() as u32, PWSTR(buf.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None)
            };
            if status != ERROR_SUCCESS {
                return out;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }

    /// Text values only, with environment variables expanded.
    fn commands(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut name = vec![0u16; 16384];
        let mut data = vec![0u16; 32768];
        for index in 0.. {
            let mut name_len = name.len() as u32;
            let mut data_len = (data.len() * 2) as u32;
            let mut kind = 0u32;
            let status = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    PWSTR(name.as_mut_ptr()),
                    &mut name_len,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr() as *mut u8),
                    Some(&mut data_len),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            let kind = REG_VALUE_TYPE(kind);
            let value_name = String::from_utf16_lossy(&name[..name_len as usize]);
            if value_name.is_empty() || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
                continue;
            }
            let text = from_wide(&data[..(data_len / 2) as usize]);
            if !text.trim().is_empty() {
                out.push((value_name, expand_env(&text)));
            }
        }
        out
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn read_binary(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 64];
    let mut len = buf.len() as u32;
    let status = unsafe {
        RegGetValueW(root, PCWSTR(wide(path).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut len))
    };
    buf.truncate(len as usize);
    (status == ERROR_SUCCESS).then_some(buf)
}

fn read_dword(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(root, PCWSTR(wide(path).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as *mut c_void), Some(&mut len))
    };
    (status == ERROR_SUCCESS).then_some(value)
}

fn write_value(root: HKEY, path: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    let status = unsafe {
        RegSetKeyValueW(root, PCWSTR(wide(path).as_ptr()), PCWSTR(wide(name).as_ptr()), kind.0, Some(data.as_ptr() as *const c_void), data.len() as u32)
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows refused the change (error {})", status.0))
    }
}

// ---------- on/off state ----------

/// Bit 0 of the first StartupApproved byte means "disabled". No value means enabled.
fn approved_enabled(data: Option<&[u8]>) -> bool {
    data.and_then(|d| d.first()).map_or(true, |b| b & 1 == 0)
}

fn approved_bytes(old: Option<&[u8]>, enabled: bool, now: FILETIME) -> [u8; APPROVED_LEN] {
    let mut out = [0u8; APPROVED_LEN];
    let flags = old.and_then(|d| d.first()).copied().unwrap_or(2);
    if enabled {
        out[0] = flags & !1;
    } else {
        out[0] = flags | 1;
        out[4..8].copy_from_slice(&now.dwLowDateTime.to_le_bytes());
        out[8..12].copy_from_slice(&now.dwHighDateTime.to_le_bytes());
    }
    out
}

pub fn set_enabled(entry: &StartupEntry, enabled: bool) -> Result<(), String> {
    if entry.locked {
        return Err("Managed by group policy".into());
    }
    if entry.source == Source::Packaged {
        let state = if enabled { TASK_ENABLED } else { TASK_DISABLED_BY_USER };
        let path = format!(r"{PACKAGED}\{}", entry.name);
        return write_value(HKEY_CURRENT_USER, &path, "State", REG_DWORD, &state.to_le_bytes());
    }
    let (root, path) = entry.source.approved_key();
    let old = read_binary(root, &path, &entry.name);
    let now = unsafe { GetSystemTimeAsFileTime() };
    write_value(root, &path, &entry.name, REG_BINARY, &approved_bytes(old.as_deref(), enabled, now))
}

// ---------- enumeration ----------

/// Needs COM initialized on the calling thread (shortcut targets).
pub fn list() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    for (source, root, path) in [
        (Source::UserRun, HKEY_CURRENT_USER, RUN),
        (Source::MachineRun, HKEY_LOCAL_MACHINE, RUN),
        (Source::MachineRun32, HKEY_LOCAL_MACHINE, RUN32),
    ] {
        let Some(key) = Key::open(root, path) else { continue };
        for (name, command) in key.commands() {
            let exe = exe_from_command(&command, |p| Path::new(p).is_file());
            let title = friendly_title(&name, &exe);
            out.push(with_state(source, name, title, exe));
        }
    }
    list_folder(Source::UserFolder, &mut out);
    list_folder(Source::CommonFolder, &mut out);
    list_packaged(&mut out);

    let mut seen = HashSet::new();
    out.retain(|e| seen.insert(e.id()));
    out.sort_by_cached_key(|e| (!e.enabled, e.title.to_lowercase()));
    out
}

fn with_state(source: Source, name: String, title: String, exe_path: String) -> StartupEntry {
    let (root, path) = source.approved_key();
    let enabled = approved_enabled(read_binary(root, &path, &name).as_deref());
    StartupEntry { source, name, title, exe_path, enabled, locked: false }
}

fn list_folder(source: Source, out: &mut Vec<StartupEntry>) {
    let id = if source == Source::UserFolder { FOLDERID_Startup } else { FOLDERID_CommonStartup };
    let dir = unsafe {
        let Ok(raw) = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) else { return };
        let dir = raw.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(raw.0 as *const c_void));
        dir
    };
    let Ok(files) = std::fs::read_dir(dir) else { return };
    for file in files.flatten() {
        let path = file.path();
        let name = file.file_name().to_string_lossy().into_owned();
        if !path.is_file() || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
        let full = path.to_string_lossy().into_owned();
        let is_link = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        let exe = if is_link { shortcut_target(&full).unwrap_or(full) } else { full };
        out.push(with_state(source, name, title, exe));
    }
}

fn list_packaged(out: &mut Vec<StartupEntry>) {
    let Some(root) = Key::open(HKEY_CURRENT_USER, PACKAGED) else { return };
    for family in root.subkeys() {
        let family_path = format!(r"{PACKAGED}\{family}");
        let Some(key) = Key::open(HKEY_CURRENT_USER, &family_path) else { continue };
        for task in key.subkeys() {
            let Some(state) = read_dword(HKEY_CURRENT_USER, &format!(r"{family_path}\{task}"), "State") else { continue };
            // Uninstalled packages leave their state behind
            let Some(location) = package_location(&family) else { break };
            out.push(StartupEntry {
                source: Source::Packaged,
                name: format!(r"{family}\{task}"),
                title: package_title(&family),
                exe_path: location,
                enabled: state == TASK_ENABLED || state == TASK_ENABLED_BY_POLICY,
                locked: state == TASK_DISABLED_BY_POLICY || state == TASK_ENABLED_BY_POLICY,
            });
        }
    }
}

fn package_title(family: &str) -> String {
    let name = family.split('_').next().unwrap_or(family);
    match name.split_once('.') {
        Some((publisher, "App")) => publisher.to_string(),
        Some((_, rest)) if !rest.is_empty() => rest.to_string(),
        _ => name.to_string(),
    }
}

fn package_location(family: &str) -> Option<String> {
    let family = wide(family);
    unsafe {
        let (mut count, mut len) = (0u32, 0u32);
        let _ = GetPackagesByPackageFamily(PCWSTR(family.as_ptr()), &mut count, None, &mut len, PWSTR::null());
        if count == 0 || len == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buf = vec![0u16; len as usize];
        let status = GetPackagesByPackageFamily(PCWSTR(family.as_ptr()), &mut count, Some(names.as_mut_ptr()), &mut len, PWSTR(buf.as_mut_ptr()));
        if status != ERROR_SUCCESS || count == 0 {
            return None;
        }
        let mut path = vec![0u16; 1024];
        let mut path_len = path.len() as u32;
        let status = GetPackagePathByFullName(PCWSTR(names[0].0), &mut path_len, PWSTR(path.as_mut_ptr()));
        (status == ERROR_SUCCESS).then(|| from_wide(&path))
    }
}

fn shortcut_target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(PCWSTR(wide(path).as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; MAX_PATH as usize];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let target = from_wide(&buf);
        (!target.is_empty()).then_some(target)
    }
}

fn expand_env(text: &str) -> String {
    let source = wide(text);
    unsafe {
        let len = ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), None);
        let mut buf = vec![0u16; len as usize];
        if len == 0 || ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut buf)) == 0 {
            return text.to_string();
        }
        from_wide(&buf)
    }
}

/// Unquoted commands may contain spaces, so take the shortest prefix that is a real file.
fn exe_from_command(command: &str, is_file: impl Fn(&str) -> bool) -> String {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest).to_string();
    }
    let ends = command.match_indices(' ').map(|(i, _)| i).chain(std::iter::once(command.len()));
    for end in ends {
        let candidate = &command[..end];
        if is_file(candidate) {
            return candidate.to_string();
        }
    }
    // Missing file (uninstalled app, unplugged drive): stop after the extension
    match command.to_ascii_lowercase().find(".exe ") {
        Some(i) => command[..i + 4].to_string(),
        None => command.to_string(),
    }
}

fn friendly_title(name: &str, exe: &str) -> String {
    // Launchers describe themselves, not the app they start
    const HOSTS: [&str; 6] = ["update", "rundll32", "cmd", "powershell", "wscript", "mshta"];
    let stem = Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    if HOSTS.contains(&stem.as_str()) {
        return name.to_string();
    }
    file_description(exe).unwrap_or_else(|| name.to_string())
}

fn file_description(exe: &str) -> Option<String> {
    let path = wide(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 {
            return None;
        }
        // u32 storage keeps the block aligned for the translation table
        let mut block = vec![0u32; (size as usize).div_ceil(4)];
        let data = block.as_mut_ptr() as *mut c_void;
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), 0, size, data).ok()?;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() || len < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(ptr as *const u16, 2);
        let query = wide(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]));
        if !VerQueryValueW(data, PCWSTR(query.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let text = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

// ---------- elevation ----------

fn to_hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<String> {
    if !s.is_ascii() || s.len() % 2 != 0 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

/// Applies a change, asking for administrator rights only when the entry needs them.
pub fn apply(entry: &StartupEntry, enabled: bool) -> Result<(), String> {
    if !entry.source.needs_admin() {
        return set_enabled(entry, enabled);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = wide(&exe.to_string_lossy());
    let state = if enabled { "on" } else { "off" };
    // Hex keeps quotes and backslashes in names from reaching the command line
    let args = wide(&format!("{ELEVATED_ARG} {} {state}", to_hex(&entry.id())));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| "Administrator approval was cancelled".to_string())?;
        if info.hProcess.is_invalid() {
            return Err("Could not start the elevated helper".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 { Ok(()) } else { Err("Windows refused the change".into()) }
    }
}

/// Entry point of the elevated helper. Only touches machine-wide entries that exist right now.
pub fn run_elevated(args: &[String]) -> i32 {
    let [id, state] = args else { return 2 };
    let enabled = match state.as_str() {
        "on" => true,
        "off" => false,
        _ => return 2,
    };
    let Some(id) = from_hex(id) else { return 2 };
    match list().iter().find(|e| e.source.needs_admin() && e.id() == id) {
        Some(entry) if set_enabled(entry, enabled).is_ok() => 0,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Registry::RegDeleteKeyValueW;

    #[test]
    fn names_packages() {
        assert_eq!(package_title("LocalSend.App_abc"), "LocalSend");
        assert_eq!(package_title("Microsoft.Todos_abc"), "Todos");
        assert_eq!(package_title("Claude_abc"), "Claude");
    }

    #[test]
    fn reads_task_manager_state_bytes() {
        for (byte, enabled) in [(2u8, true), (6, true), (3, false), (7, false)] {
            assert_eq!(approved_enabled(Some(&[byte, 0, 0])), enabled);
        }
        assert!(approved_enabled(None));
        assert!(approved_enabled(Some(&[])));
    }

    #[test]
    fn writes_state_and_preserves_other_flags() {
        let now = FILETIME { dwLowDateTime: 0x04030201, dwHighDateTime: 0x08070605 };
        assert_eq!(approved_bytes(None, false, now), [3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(approved_bytes(Some(&[3, 0, 0, 0, 9]), true, now), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(approved_bytes(Some(&[7]), true, now)[0], 6);
    }

    #[test]
    fn finds_exe_in_command_lines() {
        let none = |_: &str| false;
        assert_eq!(exe_from_command(r#""C:\A B\x.exe" --min"#, none), r"C:\A B\x.exe");
        assert_eq!(exe_from_command(r"C:\A B\x.exe /s", |p| p == r"C:\A B\x.exe"), r"C:\A B\x.exe");
        assert_eq!(exe_from_command(r"C:\x.exe -a", none), r"C:\x.exe");
        assert_eq!(exe_from_command(r"D:\LM Studio\LM Studio.exe --hidden", none), r"D:\LM Studio\LM Studio.exe");
        assert_eq!(exe_from_command(r#"""#, none), "");
    }

    #[test]
    fn hex_round_trips_and_rejects_garbage() {
        let s = "MachineRun|a \"b\" \\ é";
        assert_eq!(from_hex(&to_hex(s)).as_deref(), Some(s));
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
        assert!(from_hex("éé").is_none());
    }

    #[test]
    fn elevated_helper_rejects_user_and_unknown_entries() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let run = |id: &str, state: &str| run_elevated(&[to_hex(id), state.to_string()]);
        assert_eq!(run("MachineRun|does-not-exist-obsidian", "off"), 1);
        if let Some(user) = list().iter().find(|e| !e.source.needs_admin()) {
            assert_eq!(run(&user.id(), "off"), 1);
        }
        assert_eq!(run("x", "maybe"), 2);
        assert_eq!(run_elevated(&[]), 2);
    }

    /// Creates, toggles, and removes a throwaway HKCU entry.
    #[test]
    #[ignore]
    fn toggles_a_real_entry() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        const NAME: &str = "ObsidianMonSelfTest";
        let command: Vec<u8> = wide(r"C:\Windows\System32\notepad.exe").iter().flat_map(|c| c.to_le_bytes()).collect();
        write_value(HKEY_CURRENT_USER, RUN, NAME, REG_SZ, &command).unwrap();
        let find = || list().into_iter().find(|e| e.source == Source::UserRun && e.name == NAME);
        let before = find();
        let off = before.as_ref().map(|e| apply(e, false));
        let disabled = find();
        let on = before.as_ref().map(|e| apply(e, true));
        let enabled = find();
        let (root, approved) = Source::UserRun.approved_key();
        unsafe {
            let name = wide(NAME);
            let _ = RegDeleteKeyValueW(root, PCWSTR(wide(RUN).as_ptr()), PCWSTR(name.as_ptr()));
            let _ = RegDeleteKeyValueW(root, PCWSTR(wide(&approved).as_ptr()), PCWSTR(name.as_ptr()));
        }
        assert!(before.unwrap().enabled);
        assert_eq!(off, Some(Ok(())));
        assert!(!disabled.unwrap().enabled);
        assert_eq!(on, Some(Ok(())));
        assert!(enabled.unwrap().enabled);
        assert!(find().is_none());
    }

    #[test]
    #[ignore]
    fn prints_entries() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let t = std::time::Instant::now();
        let all = list();
        println!("{} entries in {:?}", all.len(), t.elapsed());
        for e in all {
            println!("{} {:9} {} | {} | {}", if e.enabled { "ON " } else { "off" }, e.source.label(), e.title, e.name, e.exe_path);
        }
    }
}
