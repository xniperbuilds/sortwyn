// Sortwyn desktop app: search window, Quick Search box (global hotkey), tray.
// no console window, in debug builds too (it opened on top of the app)
#![windows_subsystem = "windows"]

mod organize;
mod quick;
mod search;
mod settings;
mod views;
mod library;
mod notes;
mod shell;
mod space;

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use settings::Settings;

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub local: Arc<search::Local>,
    /// The hotkey actually registered (may differ from the preferred one if that was taken).
    pub hotkey: Mutex<Option<String>>,
    pub org: organize::Org,
}

// Ctrl+Alt+Space is last: other apps use it for their own quick-entry box, and whoever starts first
// at sign-in would take it from the other.
const HOTKEYS: &[&str] = &["ctrl+shift+space", "alt+shift+f", "ctrl+alt+f", "ctrl+alt+s", "ctrl+alt+space"];

/// Tray "Quick Search (…)" item, kept so its text follows the hotkey.
static QUICK_ITEM: std::sync::OnceLock<MenuItem<tauri::Wry>> = std::sync::OnceLock::new();
fn quick_label(k: Option<&str>) -> String {
    match k {
        Some(k) => format!("Quick Search  ({})", k.split('+').map(|p| { let mut c = p.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join("+")),
        None => "Quick Search  (no free hotkey — choose one in Settings)".into(),
    }
}

/// The hotkey "Automatic" picked last time. Tried first next time, so the key stays the same
/// across restarts even when Sortwyn starts before (or after) another app that wants one of them.
fn last_auto_path() -> std::path::PathBuf {
    std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("hotkey_last.txt")
}

/// Registers the first free hotkey (preferred one first). Returns what was registered.
fn register_hotkey(app: &AppHandle, preferred: &str) -> Option<String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let mut list: Vec<String> = vec![];
    let preferred = preferred.to_lowercase();
    let last = if preferred.is_empty() { std::fs::read_to_string(last_auto_path()).unwrap_or_default().trim().to_lowercase() } else { String::new() };
    for k in [preferred.clone(), last].into_iter().chain(HOTKEYS.iter().map(|s| s.to_string())) {
        if !k.is_empty() && !list.contains(&k) { list.push(k); }
    }
    for k in list {
        let ok = gs.on_shortcut(k.as_str(), |app, _sc, ev| {
            if ev.state == ShortcutState::Pressed { quick::toggle(app); }
        });
        if ok.is_ok() {
            if preferred.is_empty() { let _ = std::fs::write(last_auto_path(), &k); }
            return Some(k);
        }
    }
    None
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[tauri::command]
async fn search(state: tauri::State<'_, AppState>, q: String, limit: usize, sort: String, desc: bool) -> Result<search::SearchOut, String> {
    let local = state.local.clone();
    tauri::async_runtime::spawn_blocking(move || search::run(&local, q, limit, &sort, desc)).await.map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct StatusOut { mode: &'static str, items: usize, volumes: Vec<String>, hotkey: Option<String>, content: String, content_roots: Vec<String> }

#[tauri::command]
async fn status(state: tauri::State<'_, AppState>) -> Result<StatusOut, String> {
    let hotkey = state.hotkey.lock().unwrap().clone();
    let local = state.local.clone();
    let content = local.content_status.lock().unwrap().clone();
    let content_roots: Vec<String> = state.settings.lock().unwrap().all_content_roots().iter().map(|p| p.to_string_lossy().into_owned()).collect();
    tauri::async_runtime::spawn_blocking(move || match sortwyn_proto::client::call(&sortwyn_proto::Request::Status) {
        Ok(sortwyn_proto::Reply::Status { ready, items, volumes, .. }) => StatusOut {
            mode: if ready { "service" } else { "building" },
            items,
            volumes: volumes.into_iter().map(|v| v.root).collect(),
            hotkey, content, content_roots,
        },
        _ => {
            let g = local.idx.read().unwrap();
            match g.as_ref() {
                Some(i) => StatusOut { mode: "local", items: i.live_len(), volumes: i.volumes().iter().map(|v| v.root.clone()).collect(), hotkey, content, content_roots },
                None => { drop(g); search::build_local(local.clone()); StatusOut { mode: "building", items: 0, volumes: vec![], hotkey, content, content_roots } }
            }
        }
    }).await.map_err(|e| e.to_string())
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).exists() { return Err("This item no longer exists.".into()); }
    let (verb, p) = (wide("open"), wide(&path));
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL)
    };
    if (r as isize) <= 32 { Err(format!("Windows could not open it (code {})", r as isize)) } else { Ok(()) }
}

#[tauri::command]
fn show_in_folder(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if !std::path::Path::new(&path).exists() { return Err("This item no longer exists.".into()); }
    std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.replace('"', ""))).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// The real Downloads / Desktop folders (Windows may have moved them, e.g. Desktop into OneDrive).
fn known_folder(id: &windows::core::GUID, fallback: &str) -> String {
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() { return s; }
        }
    }
    std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default().join(fallback).to_string_lossy().into_owned()
}

#[tauri::command]
fn downloads_dir() -> String { known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads, "Downloads") }

#[tauri::command]
fn desktop_dir() -> String { known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop, "Desktop") }

/// Our community links, opened in the default browser. Only these two: the page cannot ask
/// Windows to open anything else through this.
#[tauri::command]
fn open_link(which: String) -> Result<(), String> {
    let url = match which.as_str() {
        "wa" => "https://whatsapp.com/channel/0029VaCwtj965yDBAu7ws320",
        "tg" => "https://t.me/vexorbuilds",
        _ => return Err("unknown link".into()),
    };
    let (verb, p) = (wide("open"), wide(url));
    unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
    Ok(())
}

#[tauri::command]
fn app_version(app: AppHandle) -> String { app.package_info().version.to_string() }

/// Opens the user guide that ships next to the app (falls back to the copy in the app folder).
#[tauri::command]
fn open_guide() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let p = exe.parent().map(|d| d.join("Sortwyn Guide.html")).filter(|p| p.is_file()).ok_or("The guide is installed with Sortwyn (Start menu → Sortwyn Guide).")?;
    open_path(p.to_string_lossy().into_owned())
}

#[tauri::command]
fn get_settings(state: tauri::State<'_, AppState>) -> Settings { state.settings.lock().unwrap().clone() }

#[tauri::command]
fn set_settings(app: AppHandle, state: tauri::State<'_, AppState>, settings: Settings) -> Result<Settings, String> {
    let s = settings.sanitized();
    let hotkey_changed = state.settings.lock().unwrap().hotkey != s.hotkey;
    *state.settings.lock().unwrap() = s.clone();
    s.save();
    if hotkey_changed {
        let k = register_hotkey(&app, &s.hotkey);
        if let Some(item) = QUICK_ITEM.get() { let _ = item.set_text(quick_label(k.as_deref())); }
        *state.hotkey.lock().unwrap() = k;
    }
    shell::set_menu(s.explorer_menu);
    shell::set_autostart(s.start_with_windows);
    let _ = app.emit("settings-changed", &s);
    Ok(s)
}

#[tauri::command]
fn hide_quick(app: AppHandle) {
    if let Some(w) = app.get_webview_window("quick") { let _ = w.hide(); }
}

/// Quick Search -> full window with the same query (Tab).
#[tauri::command]
fn open_main_with(app: AppHandle, q: String) {
    hide_quick(app.clone());
    show_main(&app);
    let _ = app.emit_to("main", "set-query", q);
}

#[tauri::command]
fn preview_quick(app: AppHandle) { quick::show(&app); }

fn main() {
    let settings = Settings::load();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| { show_main(app); shell::handle(app, &args, true); }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState { settings: Mutex::new(settings), local: Arc::new(search::Local::default()), hotkey: Mutex::new(None), org: organize::Org::open() })
        .invoke_handler(tauri::generate_handler![search, status, downloads_dir, desktop_dir, open_guide, open_link, app_version, open_path, show_in_folder, get_settings, set_settings, hide_quick, open_main_with, preview_quick,
            organize::organize_scan, organize::organize_apply, organize::organize_apply_inside, organize::leave_candidates, organize::timeline, organize::undo_batch, organize::undo_action, organize::where_did_it_go, organize::organize_root,
            organize::list_drives, organize::learn_layout, organize::drive_scan, organize::drive_apply, organize::drive_history, organize::drive_undo, views::views_list, views::views_put_back,
            organize::dupes_default_roots, organize::dupes_scan, organize::dupes_recycle, organize::similar_scan, organize::similar_recycle, organize::thumb,
            library::library, library::lib_fav, library::lib_collection, shell::take_shell_action,
            space::space_scan, space::space_open, space::junk_find, space::junk_clean,
            notes::notes_list, notes::notes_save, notes::notes_delete, notes::notes_paths, notes::notes_export, notes::notes_import])
        .setup(|app| {
            let handle = app.handle().clone();
            organize::start_auto(handle.clone());
            organize::start_drive_watch(handle.clone());
            let (menu_on, auto_on) = { let st = app.state::<AppState>(); let s = st.settings.lock().unwrap(); (s.explorer_menu, s.start_with_windows) };
            std::thread::spawn(move || { shell::set_menu(menu_on); shell::set_autostart(auto_on); });
            // the window is created hidden; started with Windows (--background) it stays that way
            // and Sortwyn waits in the tray, otherwise it is shown now (no flash at sign-in)
            if !std::env::args().any(|a| a == "--background") { show_main(&handle); }
            views::start(|| Settings::load().folder_views);
            // "found inside": read the user's documents in the background (as the user)
            search::start_content(app.state::<AppState>().local.clone(), || Settings::load().all_content_roots());
            let preferred = app.state::<AppState>().settings.lock().unwrap().hotkey.clone();
            *app.state::<AppState>().hotkey.lock().unwrap() = register_hotkey(&handle, &preferred);

            let open = MenuItem::with_id(app, "open", "Open Sortwyn", true, None::<&str>)?;
            let label = quick_label(app.state::<AppState>().hotkey.lock().unwrap().as_deref());
            let qs = MenuItem::with_id(app, "quick", label, true, None::<&str>)?;
            let _ = QUICK_ITEM.set(qs.clone());
            let quit = MenuItem::with_id(app, "quit", "Quit Sortwyn", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &qs, &quit])?;
            TrayIconBuilder::with_id("sortwyn")
                .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
                .tooltip("Sortwyn")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "open" => show_main(app),
                    "quick" => quick::show(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|win, ev| match (win.label(), ev) {
            // closing the main window keeps Sortwyn in the tray (Quick Search keeps working)
            ("main", WindowEvent::CloseRequested { api, .. }) => { api.prevent_close(); let _ = win.hide(); }
            ("quick", WindowEvent::Focused(false)) => {
                let _ = win.hide();
                let st = win.state::<AppState>();
                let s = st.settings.lock().unwrap();
                if s.quick_position == "last" { s.save(); } // drag position, written once per close
            }
            ("quick", WindowEvent::Moved(p)) => {
                let st = win.state::<AppState>();
                let mut s = st.settings.lock().unwrap();
                if s.quick_position == "last" && win.is_visible().unwrap_or(false) { s.quick_last = Some((p.x, p.y)); }
            }
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("Sortwyn failed to start");
}
