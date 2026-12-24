//! Auto folder views (plan §7): when a folder opens in Explorer, Sortwyn sets the view that suits
//! it once; Explorer remembers it from then on. A folder whose view the user changes afterwards is
//! theirs and is never touched again. "Put back" restores the view each folder had before.
//! Store: %LOCALAPPDATA%\Sortwyn\views.json.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sortwyn_organize::views::{decide, Look};
use windows::core::{Interface, PWSTR};
use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_ItemNameDisplay};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IServiceProvider, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IFolderView2, IPersistFolder2, IShellBrowser, IShellWindows, SHGetNameFromIDList, ShellWindows, FOLDERVIEWMODE, FVM_DETAILS, FVM_ICON,
    SIGDN_FILESYSPATH, SID_STopLevelBrowser, SORTCOLUMN, SORT_ASCENDING, SORT_DESCENDING,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum State { Set, User, Restore }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry { pub path: String, pub look: Look, pub mode: i32, pub px: i32, pub prev_mode: i32, pub prev_px: i32, pub state: State, pub ts: i64 }

fn store_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("views.json")
}
pub fn load() -> HashMap<String, Entry> {
    std::fs::read(store_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn save(m: &HashMap<String, Entry>) {
    let p = store_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec(m).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}
static STORE: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Entry>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(load()));
fn key(p: &str) -> String { p.trim_end_matches('\\').to_lowercase() }

unsafe fn folder_path(fv: &IFolderView2) -> Option<String> {
    let pf: IPersistFolder2 = fv.GetFolder().ok()?;
    let pidl: *mut ITEMIDLIST = pf.GetCurFolder().ok()?;
    let r = SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH).ok().map(|p: PWSTR| {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    });
    CoTaskMemFree(Some(pidl as _));
    r
}

unsafe fn open_views() -> Vec<(String, IFolderView2)> {
    let mut out = vec![];
    let Ok(sw) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else { return out };
    let n = sw.Count().unwrap_or(0);
    for i in 0..n {
        let Ok(disp) = sw.Item(&VARIANT::from(i)) else { continue };
        let Ok(sp) = disp.cast::<IServiceProvider>() else { continue };
        let Ok(sb) = sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) else { continue };
        let Ok(view) = sb.QueryActiveShellView() else { continue };
        let Ok(fv) = view.cast::<IFolderView2>() else { continue };
        if let Some(p) = folder_path(&fv) { if !p.is_empty() { out.push((p, fv)); } }
    }
    out
}

unsafe fn current(fv: &IFolderView2) -> Option<(i32, i32)> {
    let (mut m, mut s) = (FOLDERVIEWMODE(0), 0i32);
    fv.GetViewModeAndIconSize(&mut m, &mut s).ok()?;
    Some((m.0, s))
}

unsafe fn apply(fv: &IFolderView2, look: Look) -> Option<(i32, i32)> {
    let date_desc = [SORTCOLUMN { propkey: PKEY_DateModified, direction: SORT_DESCENDING }];
    match look {
        Look::Pictures => { fv.SetViewModeAndIconSize(FVM_ICON, 96).ok()?; }
        Look::Music => {
            fv.SetViewModeAndIconSize(FVM_DETAILS, 16).ok()?;
            let _ = fv.SetSortColumns(&[SORTCOLUMN { propkey: PKEY_ItemNameDisplay, direction: SORT_ASCENDING }]);
        }
        Look::Documents => { fv.SetViewModeAndIconSize(FVM_DETAILS, 16).ok()?; let _ = fv.SetSortColumns(&date_desc); }
        Look::Downloads => {
            fv.SetViewModeAndIconSize(FVM_DETAILS, 16).ok()?;
            let _ = fv.SetSortColumns(&date_desc);
            let _ = fv.SetGroupBy(&PKEY_DateModified, false);
        }
    }
    current(fv)
}

fn skip(path: &str) -> bool {
    let p = Path::new(path);
    sortwyn_organize::protect::system_place(&p.join("x")) || path.starts_with(r"\\") // network shares: slow to read
}

/// Runs for the life of the app on its own COM thread. `enabled` is read every pass.
pub fn start(enabled: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() { return; }
        let downloads = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads");
        // set this session: path -> (when, look); Explorer may still be restoring its own saved
        // view for a moment after the window opens, so early differences are re-applied, not
        // taken as the user's choice
        let mut recent: HashMap<String, (Instant, Look)> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_millis(900));
            let on = enabled();
            let views = open_views();
            let mut store = STORE.lock().unwrap();
            let mut dirty = false;
            for (path, fv) in views {
                let k = key(&path);
                let Some(cur) = current(&fv) else { continue };
                match store.get(&k).map(|e| e.state.clone()) {
                    Some(State::User) => {}
                    Some(State::Restore) => {
                        let e = store.get_mut(&k).unwrap();
                        if fv.SetViewModeAndIconSize(FOLDERVIEWMODE(e.prev_mode), e.prev_px).is_ok() { e.state = State::User; dirty = true; }
                    }
                    Some(State::Set) => {
                        let e = store.get_mut(&k).unwrap();
                        if cur != (e.mode, e.px) {
                            match recent.get(&k) {
                                Some((t, look)) if t.elapsed() < Duration::from_secs(4) => { let _ = apply(&fv, *look); }
                                _ => { e.state = State::User; dirty = true; } // the user chose another view
                            }
                        }
                    }
                    None if on && !skip(&path) => {
                        let Some(look) = decide(Path::new(&path), &downloads) else { continue };
                        if let Some((m, px)) = apply(&fv, look) {
                            store.insert(k.clone(), Entry { path: path.clone(), look, mode: m, px, prev_mode: cur.0, prev_px: cur.1, state: State::Set, ts: chrono_now() });
                            recent.insert(k, (Instant::now(), look));
                            dirty = true;
                        }
                    }
                    None => {}
                }
            }
            if dirty { save(&store); }
        }
    });
}

fn chrono_now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

// ---------------- commands ----------------

#[derive(Serialize)]
pub struct ViewRow { pub path: String, pub look: &'static str, pub state: &'static str, pub ts: i64 }

#[tauri::command]
pub fn views_list() -> Vec<ViewRow> {
    let mut v: Vec<ViewRow> = STORE.lock().unwrap().values().cloned().map(|e| ViewRow {
        look: e.look.label(),
        state: match e.state { State::Set => "set", State::User => "yours", State::Restore => "putting back" },
        path: e.path, ts: e.ts,
    }).collect();
    v.sort_by(|a, b| b.ts.cmp(&a.ts));
    v
}

/// Put back the views Sortwyn set (each folder gets its old view the next time it is open; open
/// ones within a second). Folders are then left alone for good.
#[tauri::command]
pub fn views_put_back() -> usize {
    let mut m = STORE.lock().unwrap();
    let mut n = 0;
    for e in m.values_mut() { if e.state == State::Set { e.state = State::Restore; n += 1; } }
    save(&m);
    n
}
