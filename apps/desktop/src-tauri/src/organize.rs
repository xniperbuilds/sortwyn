//! Organize + Timeline commands. Moves run in the app, as the user (never in the SYSTEM service).
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use sortwyn_organize::journal::{Action, Batch, Journal, UndoReport};
use sortwyn_organize::plan::{self, ApplyReport, Plan, Suggestion};

pub struct Org { pub journal: Mutex<Option<Journal>> }

impl Org {
    pub fn open() -> Org {
        let j = Journal::open(&Journal::default_path()).ok();
        if let Some(j) = &j { let _ = j.recover(); } // settle moves a crash left half-done
        Org { journal: Mutex::new(j) }
    }
}

fn downloads() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads")
}

#[derive(Serialize)]
pub struct ScanOut {
    pub folder: String,
    #[serde(flatten)] pub plan: Plan,
    /// files inside mixed sub-folders, each going to a sub-folder of its own folder
    pub inner: Vec<Suggestion>,
    pub inner_skipped: Vec<sortwyn_organize::plan::Skipped>,
}

/// `into`: "same" = new folders inside the scanned folder (default), "sortwyn" = %USERPROFILE%\Sortwyn.
#[tauri::command]
pub async fn organize_scan(state: tauri::State<'_, crate::AppState>, folder: Option<String>, into: Option<String>, deep: Option<bool>) -> Result<ScanOut, String> {
    // text of documents from the "found inside" index: lets `1.pdf` with an invoice inside go to Invoices
    let texts: std::collections::HashMap<String, String> = {
        let ci = state.local.content.read().unwrap();
        ci.docs.iter().map(|d| (d.path.to_lowercase(), d.text.clone())).collect()
    };
    let folder = folder.filter(|f| !f.trim().is_empty()).map(PathBuf::from).unwrap_or_else(downloads);
    if !folder.is_dir() { return Err(format!("“{}” is not a folder on this PC.", folder.display())); }
    if sortwyn_organize::protect::system_place(&folder.join("x")) { return Err("Windows and program folders are never organized.".into()); }
    let exclude: Vec<PathBuf> = crate::settings::Settings::load().auto_exclude.iter().map(PathBuf::from).collect();
    if exclude.iter().any(|x| folder.starts_with(x)) { return Err("You asked Sortwyn never to touch this folder (Settings → Auto organize → Never touch).".into()); }
    let root = match into.as_deref() {
        Some("sortwyn") => plan::default_root(),
        Some("inside") => folder.join(sortwyn_organize::auto::INSIDE_NAME),
        _ => folder.clone(),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let text = |p: &std::path::Path| texts.get(&p.to_string_lossy().to_lowercase()).cloned();
        let opt = plan::Options { text: Some(&text), folders: true, whole_drive: false, full_names: false };
        let now = std::time::SystemTime::now();
        let p = plan::scan_with(&folder, &root, now, &opt);
        // mixed folders inside it, each sorted within itself (never out of it)
        let inner = if deep.unwrap_or(false) {
            let mut ex = exclude.clone();
            if root.starts_with(&folder) && root != folder { ex.push(root.clone()); }
            sortwyn_organize::deep::plan_inside(&folder, &ex, now)
        } else { plan::Plan::default() };
        ScanOut { folder: folder.to_string_lossy().into(), plan: p, inner: inner.suggestions, inner_skipped: inner.skipped }
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn organize_apply(state: tauri::State<'_, crate::AppState>, items: Vec<Suggestion>, root: String) -> Result<ApplyReport, String> {
    let root = PathBuf::from(root);
    // the root must be the Sortwyn folder, or the very folder the files sit in ("inside" mode)
    let same = |a: &std::path::Path, b: &std::path::Path| a.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches('\\'));
    let root_ok = same(&root, &plan::default_root())
        || (!items.is_empty() && items.iter().all(|s| PathBuf::from(&s.src).parent().is_some_and(|p| same(p, &root) || same(&p.join(sortwyn_organize::auto::INSIDE_NAME), &root))));
    if !root_ok || sortwyn_organize::protect::system_place(&root.join("x")) { return Err("That destination is not allowed.".into()); }
    // only items that really point inside the organize root (the UI sends back what scan gave it)
    let items: Vec<Suggestion> = items.into_iter().filter(|s| PathBuf::from(&s.dst_dir).starts_with(&root)).collect();
    let g = state.org.journal.lock().unwrap();
    let j = g.as_ref().ok_or("The history file could not be opened, so nothing was moved.")?;
    plan::apply(j, &root, &items, "suggest").map_err(|e| e.to_string())
}

/// Sorts files inside the mixed folders found by a deep scan of `folder`. Each file stays inside
/// its own folder; the whole thing is one batch (one Undo) rooted at `folder`.
#[tauri::command]
pub async fn organize_apply_inside(state: tauri::State<'_, crate::AppState>, items: Vec<Suggestion>, folder: String) -> Result<ApplyReport, String> {
    let top = PathBuf::from(&folder);
    if !top.is_dir() || sortwyn_organize::protect::system_place(&top.join("x")) { return Err("That folder is not allowed.".into()); }
    let items: Vec<Suggestion> = items.into_iter().filter(|s| {
        let src = PathBuf::from(&s.src);
        src.parent().is_some_and(|p| p.starts_with(&top) && p != top.as_path() && PathBuf::from(&s.dst_dir).starts_with(p)) && !s.is_folder
    }).collect();
    if items.is_empty() { return Err("Nothing to sort.".into()); }
    let g = state.org.journal.lock().unwrap();
    let j = g.as_ref().ok_or("The history file could not be opened, so nothing was moved.")?;
    plan::apply(j, &top, &items, "tidy-inside").map_err(|e| e.to_string())
}

/// Folders in Downloads / Desktop (or the given ones), with projects, apps and websites ticked
/// to be left alone.
#[tauri::command]
pub async fn leave_candidates(tops: Vec<String>) -> Result<Vec<sortwyn_organize::leave::Candidate>, String> {
    tauri::async_runtime::spawn_blocking(move || sortwyn_organize::leave::candidates(&tops.iter().map(PathBuf::from).collect::<Vec<_>>())).await.map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct BatchOut { #[serde(flatten)] pub batch: Batch, pub actions: Vec<Action> }

#[tauri::command]
pub fn timeline(state: tauri::State<'_, crate::AppState>, limit: Option<usize>) -> Result<Vec<BatchOut>, String> {
    let g = state.org.journal.lock().unwrap();
    let j = g.as_ref().ok_or("History unavailable")?;
    let bs = j.batches(limit.unwrap_or(50)).map_err(|e| e.to_string())?;
    bs.into_iter().map(|b| Ok(BatchOut { actions: j.actions(b.id).map_err(|e| e.to_string())?, batch: b })).collect()
}

#[tauri::command]
pub fn undo_batch(state: tauri::State<'_, crate::AppState>, id: i64) -> Result<UndoReport, String> {
    let g = state.org.journal.lock().unwrap();
    g.as_ref().ok_or("History unavailable")?.undo_batch(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn undo_action(state: tauri::State<'_, crate::AppState>, id: i64) -> Result<UndoReport, String> {
    let g = state.org.journal.lock().unwrap();
    g.as_ref().ok_or("History unavailable")?.undo_action(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn where_did_it_go(state: tauri::State<'_, crate::AppState>, text: String) -> Result<Vec<Action>, String> {
    let g = state.org.journal.lock().unwrap();
    if text.trim().len() < 2 { return Ok(vec![]); }
    g.as_ref().ok_or("History unavailable")?.find_moved(text.trim(), 50).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn organize_root() -> String { plan::default_root().to_string_lossy().into() }

// ---------------- Duplicates ----------------

#[tauri::command]
pub fn dupes_default_roots() -> Vec<String> {
    crate::search::user_roots().into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

#[tauri::command]
pub async fn dupes_scan(roots: Vec<String>, min_kb: u64) -> Result<sortwyn_organize::dupes::Report, String> {
    let roots: Vec<PathBuf> = roots.into_iter().map(PathBuf::from).filter(|p| p.is_dir() && !sortwyn_organize::protect::system_place(&p.join("x"))).collect();
    if roots.is_empty() { return Err("Choose at least one folder that exists (Windows and program folders are never scanned).".into()); }
    tauri::async_runtime::spawn_blocking(move || sortwyn_organize::dupes::find(&roots, min_kb.max(1) * 1024)).await.map_err(|e| e.to_string())
}

/// pairs: (copy to recycle, copy kept). Each pair is re-checked byte for byte before recycling.
#[tauri::command]
pub async fn dupes_recycle(pairs: Vec<(String, String)>) -> Result<sortwyn_organize::dupes::RecycleReport, String> {
    tauri::async_runtime::spawn_blocking(move || sortwyn_organize::dupes::recycle(&pairs)).await.map_err(|e| e.to_string())
}

/// Look-alike photos.
#[tauri::command]
pub async fn similar_scan(roots: Vec<String>) -> Result<sortwyn_content::similar::Report, String> {
    let roots: Vec<PathBuf> = roots.into_iter().map(PathBuf::from).filter(|p| p.is_dir() && !sortwyn_organize::protect::system_place(&p.join("x"))).collect();
    if roots.is_empty() { return Err("Choose at least one folder that exists.".into()); }
    tauri::async_runtime::spawn_blocking(move || sortwyn_content::similar::find(&roots, 20 * 1024)).await.map_err(|e| e.to_string())
}

/// A small JPEG of a picture as a data: URL (the page cannot read files itself).
#[tauri::command]
pub async fn thumb(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        if !p.is_file() || sortwyn_organize::protect::system_place(&p) { return Err("no picture".to_string()); }
        let jpg = sortwyn_content::similar::thumbnail(&p, 200).ok_or("cannot open the picture")?;
        Ok(format!("data:image/jpeg;base64,{}", b64(&jpg)))
    }).await.map_err(|e| e.to_string())?
}

fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// pairs: (look-alike to recycle, picture kept). Both are looked at again right now.
#[tauri::command]
pub async fn similar_recycle(pairs: Vec<(String, String)>) -> Result<sortwyn_organize::dupes::RecycleReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use sortwyn_content::similar::fingerprint;
        let mut rep = sortwyn_organize::dupes::RecycleReport::default();
        for (gone, kept) in pairs {
            let (g, k) = (PathBuf::from(&gone), PathBuf::from(&kept));
            let why = if gone.eq_ignore_ascii_case(&kept) { Some("same file as the kept one") }
                else if !k.is_file() { Some("the picture to keep is gone, so this one stays") }
                else if sortwyn_organize::protect::system_place(&g) { Some("Windows/program folder") }
                else {
                    match (fingerprint(&g), fingerprint(&k)) {
                        (Some(a), Some(b)) if a.same_as(&b) => None,
                        _ => Some("does not look the same any more"),
                    }
                };
            if let Some(w) = why { rep.refused.push((gone, w.into())); continue; }
            let size = std::fs::metadata(&g).map(|m| m.len()).unwrap_or(0);
            match sortwyn_organize::dupes::to_recycle_bin(&g) { Ok(()) => { rep.recycled += 1; rep.freed += size; } Err(e) => rep.refused.push((gone, e)) }
        }
        rep
    }).await.map_err(|e| e.to_string())
}

// ---------------- Drive Clean-up (plan §5.9) ----------------

#[derive(Serialize, Clone)]
pub struct DriveInfo { pub root: String, pub label: String, pub fs: String, pub kind: &'static str, pub total: u64, pub free: u64, pub system: bool, pub serial: u32 }

#[tauri::command]
pub fn list_drives() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    let mask = unsafe { GetLogicalDrives() };
    let mut out = vec![];
    for i in 0..26u8 {
        if mask & (1 << i) == 0 { continue; }
        let root = format!("{}:\\", (b'A' + i) as char);
        let w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let kind = match unsafe { GetDriveTypeW(w.as_ptr()) } { 2 => "removable", 3 => "fixed", 4 => "network", 5 => "cd", _ => continue };
        if kind == "cd" || kind == "network" { continue; }
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) } == 0 { continue; } // no medium
        let mut label = [0u16; 261];
        let mut fsn = [0u16; 261];
        let (mut serial, mut ml, mut fl) = (0u32, 0u32, 0u32);
        unsafe { GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, &mut serial, &mut ml, &mut fl, fsn.as_mut_ptr(), 261) };
        let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        out.push(DriveInfo { system: root.starts_with(&sys), root, label: s(&label), fs: s(&fsn), kind, total, free: avail, serial });
    }
    out
}

fn drive_ok(root: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(root);
    if !p.is_dir() { return Err("That drive or folder is not available.".into()); }
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
    let pl = p.to_string_lossy().to_lowercase();
    if pl.trim_end_matches('\\') == sys { return Err("The Windows drive is not cleaned up as a whole — use Organize on its folders.".into()); }
    if sortwyn_organize::protect::system_place(&p.join("x")) { return Err("Windows and program folders are never organized.".into()); }
    Ok(p)
}

/// Watches for drives being plugged in. A new drive (USB or a second disk, never the Windows
/// drive) brings the window up with a question — nothing is moved until the user chooses.
/// Drives already there when Sortwyn starts, and drives marked "don't ask again", are skipped.
pub fn start_drive_watch(app: tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    std::thread::spawn(move || {
        let key = |d: &DriveInfo| format!("{}|{}", d.root, d.serial);
        let mut known: std::collections::HashSet<String> = list_drives().iter().map(key).collect();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let now = list_drives();
            let current: std::collections::HashSet<String> = now.iter().map(key).collect();
            let never = crate::settings::Settings::load().drive_never_ask;
            for d in now.iter().filter(|d| !d.system && !known.contains(&key(d)) && !never.contains(&d.serial)) {
                if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); let _ = w.set_focus(); }
                let _ = app.emit_to("main", "drive-arrived", d);
            }
            known = current; // a drive that is unplugged and plugged in again asks again
        }
    });
}

fn drive_dest(r: &std::path::Path, at_root: bool) -> PathBuf { if at_root { r.to_path_buf() } else { r.join("Sortwyn") } }

// ---------------- "Like my PC": the user's own layout ----------------

fn layout_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("layout.json")
}

/// Learns (or reuses, if less than a day old) where this user keeps each kind of file.
fn learned_layout(force: bool) -> sortwyn_organize::layout::Layout {
    use sortwyn_organize::layout;
    let now = std::time::SystemTime::now();
    let age_ok = |l: &layout::Layout| now.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 - l.learned_at < 24 * 3600).unwrap_or(false);
    if !force { if let Some(l) = layout::load(&layout_path()).filter(age_ok) { return l; } }
    // the user's own folders, each under its library name (Documents, Pictures …)
    let roots: Vec<(String, PathBuf)> = crate::search::user_roots().into_iter()
        .map(|p| (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), p)).collect();
    let l = layout::learn(&roots, now);
    let _ = layout::save(&l, &layout_path());
    l
}

#[tauri::command]
pub async fn learn_layout(force: Option<bool>) -> Result<sortwyn_organize::layout::Layout, String> {
    tauri::async_runtime::spawn_blocking(move || learned_layout(force.unwrap_or(false))).await.map_err(|e| e.to_string())
}

/// `like_pc`: use the layout learned from this PC. `at_root`: D:\Documents … instead of D:\Sortwyn\Documents ….
#[tauri::command]
pub async fn drive_scan(root: String, like_pc: Option<bool>, at_root: Option<bool>) -> Result<sortwyn_organize::drive::DrivePlan, String> {
    let r = drive_ok(&root)?;
    let exclude: Vec<PathBuf> = crate::settings::Settings::load().auto_exclude.iter().map(PathBuf::from).collect();
    if exclude.iter().any(|x| r.starts_with(x)) { return Err("You asked Sortwyn never to touch this folder.".into()); }
    tauri::async_runtime::spawn_blocking(move || {
        let dest = drive_dest(&r, at_root.unwrap_or(false));
        let layout = like_pc.unwrap_or(false).then(|| learned_layout(false));
        let mut p = sortwyn_organize::drive::plan_drive_with(&r, &dest, std::time::SystemTime::now(), layout.as_ref());
        p.plan.suggestions.retain(|s| !exclude.iter().any(|x| std::path::Path::new(&s.src).starts_with(x)));
        p
    }).await.map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct DriveApplyOut { #[serde(flatten)] pub report: ApplyReport, pub tidied: usize }

#[tauri::command]
pub async fn drive_apply(root: String, items: Vec<Suggestion>, at_root: Option<bool>) -> Result<DriveApplyOut, String> {
    let r = drive_ok(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dest = drive_dest(&r, at_root.unwrap_or(false));
        // only items that live on this drive and go into its sorted folders
        let items: Vec<Suggestion> = items.into_iter().filter(|s| PathBuf::from(&s.src).starts_with(&r) && PathBuf::from(&s.dst_dir).starts_with(&dest)).collect();
        let report = sortwyn_organize::drive::apply(&r, &dest, &items)?;
        let moved: Vec<PathBuf> = items.iter().map(|s| PathBuf::from(&s.src)).filter(|p| !p.exists()).collect();
        let tidied = sortwyn_organize::drive::tidy_emptied(&r, &moved);
        Ok(DriveApplyOut { report, tidied })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn drive_history(root: String) -> Result<Vec<BatchOut>, String> {
    let r = drive_ok(&root)?;
    if !sortwyn_organize::drive::journal_path(&r).exists() { return Ok(vec![]); }
    let j = sortwyn_organize::drive::open_journal(&r).map_err(|e| e.to_string())?;
    let bs = j.batches(20).map_err(|e| e.to_string())?;
    bs.into_iter().map(|b| Ok(BatchOut { actions: j.actions(b.id).map_err(|e| e.to_string())?, batch: b })).collect()
}

#[tauri::command]
pub fn drive_undo(root: String, batch: i64) -> Result<UndoReport, String> {
    let r = drive_ok(&root)?;
    let j = sortwyn_organize::drive::open_journal(&r).map_err(|e| e.to_string())?;
    let rep = j.undo_batch(batch).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir(r.join("Sortwyn")); // only succeeds when nothing is left in it
    Ok(rep)
}

#[derive(Serialize, Clone)]
pub struct AutoEvent { pub batch: i64, pub moved: usize, pub folder: String }

/// Auto mode worker: every 2 minutes, if switched on, one pass over the chosen folders.
pub fn start_auto(app: tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(120));
        let s = crate::settings::Settings::load();
        if !s.auto_enabled { continue; }
        let list = sortwyn_organize::auto::folders(&s.auto_watch(), &s.auto_into);
        let opts = sortwyn_organize::auto::AutoOptions { wait: std::time::Duration::from_secs(s.auto_wait_min as u64 * 60), everything: s.auto_everything, inside_folders: s.auto_inside_folders,
            exclude: s.auto_exclude.iter().map(PathBuf::from).collect() };
        let reports = {
            let st = app.state::<crate::AppState>();
            let g = st.org.journal.lock().unwrap();
            match g.as_ref() { Some(j) => sortwyn_organize::auto::pass(j, &list, std::time::SystemTime::now(), &opts), None => vec![] }
        };
        for (folder, r) in reports {
            let _ = app.emit("auto-organized", AutoEvent { batch: r.batch, moved: r.moved, folder: folder.to_string_lossy().into() });
        }
    });
}
