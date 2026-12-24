//! Explorer right-click (plan §16): "Organize with Sortwyn", "Search here with Sortwyn" and
//! "Find duplicates here" on folders, folder backgrounds and drives. Per-user keys under
//! HKCU\Software\Classes (no admin). The menu runs `sortwyn-app.exe --organize "<folder>"` …;
//! a running Sortwyn receives it through the single-instance hand-off.
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct ShellAction { pub action: String, pub path: String }

static PENDING: Mutex<Option<ShellAction>> = Mutex::new(None);

pub fn parse(args: &[String]) -> Option<ShellAction> {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let action = match a.as_str() { "--organize" => "organize", "--search" => "search", "--dupes" => "dupes", _ => continue };
        let path = it.next()?.trim().trim_matches('"').to_string();
        // a drive root comes as `D:` or `D:"` from %V / %1
        let path = if path.len() == 2 && path.ends_with(':') { format!("{path}\\") } else { path };
        if !std::path::Path::new(&path).is_dir() { return None; }
        return Some(ShellAction { action: action.into(), path });
    }
    None
}

/// First start: keep it until the page asks. Already running: send it to the page now.
pub fn handle(app: &AppHandle, args: &[String], running: bool) {
    let Some(a) = parse(args) else { return };
    if running { let _ = app.emit_to("main", "shell-action", a); } else { *PENDING.lock().unwrap() = Some(a); }
}

/// The page asks once it has loaded. The first ask also reads this run's own launch arguments
/// (the page can load before the app's setup has run, so setup cannot be relied on for them).
#[tauri::command]
pub fn take_shell_action() -> Option<ShellAction> {
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    if FIRST.swap(false, std::sync::atomic::Ordering::SeqCst) {
        if let Some(a) = parse(&std::env::args().collect::<Vec<_>>()) { PENDING.lock().unwrap().take(); return Some(a); }
    }
    PENDING.lock().unwrap().take()
}

// ---------------- registry ----------------
use windows_sys::Win32::System::Registry::{RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, RegCloseKey, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ, REG_OPTION_NON_VOLATILE};

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn set(key: &str, name: Option<&str>, val: &str) -> bool {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        if RegCreateKeyExW(HKEY_CURRENT_USER, w(key).as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) != 0 { return false; }
        let v = w(val);
        let n = name.map(w);
        let r = RegSetValueExW(h, n.as_ref().map_or(std::ptr::null(), |x| x.as_ptr()), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
        RegCloseKey(h);
        r == 0
    }
}

const VERBS: [(&str, &str, &str); 3] = [
    ("SortwynOrganize", "Organize with Sortwyn", "--organize"),
    ("SortwynSearch", "Search here with Sortwyn", "--search"),
    ("SortwynDupes", "Find duplicates here (Sortwyn)", "--dupes"),
];
// folder icon, inside a folder (empty space), drive icon
const PLACES: [(&str, &str); 3] = [(r"Software\Classes\Directory\shell", "%1"), (r"Software\Classes\Directory\Background\shell", "%V"), (r"Software\Classes\Drive\shell", "%1")];

/// Adds (or removes) the menu items. Returns false if Windows refused a write.
pub fn set_menu(on: bool) -> bool {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut ok = true;
    for (base, arg) in PLACES {
        for (id, label, flag) in VERBS {
            let key = format!(r"{base}\{id}");
            if on {
                ok &= set(&key, Some("MUIVerb"), label);
                ok &= set(&key, Some("Icon"), &format!("\"{exe}\",0"));
                ok &= set(&format!(r"{key}\command"), None, &format!("\"{exe}\" {flag} \"{arg}\""));
            } else {
                unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w(&key).as_ptr()); }
            }
        }
    }
    ok
}

/// Start with Windows: HKCU\...\Run\Sortwyn = "<exe>" --background (tray only, no window).
pub fn set_autostart(on: bool) -> bool {
    use windows_sys::Win32::System::Registry::RegDeleteKeyValueW;
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    if on {
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        set(RUN, Some("Sortwyn"), &format!("\"{exe}\" --background"))
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w("Sortwyn").as_ptr()) == 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn args() {
        let a = |v: &[&str]| parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let tmp = std::env::temp_dir();
        let t = tmp.to_string_lossy().to_string();
        assert_eq!(a(&["x", "--organize", &t]).unwrap().action, "organize");
        assert_eq!(a(&["x", "--search", &format!("\"{t}\"")]).unwrap().path, t);
        assert_eq!(a(&["x", "--dupes", "C:"]).unwrap().path, r"C:\");
        assert!(a(&["x", "--organize", r"C:\no\such\folder"]).is_none());
        assert!(a(&["x"]).is_none());
    }
}
