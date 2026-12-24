//! Search for the app: names come from the index service (or, if it is not running, from a local
//! index of the user's own folders); "found inside" results come from the content index of the
//! user's documents, which the app builds itself, as the user.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sortwyn_content::ContentIndex;
use sortwyn_index::query::{Query, SearchOptions, SortBy};
use sortwyn_index::{walk, Index};
use sortwyn_proto::client::call;
use sortwyn_proto::{Item, Reply, Request, Sort};

#[derive(Serialize)]
pub struct SearchOut {
    pub total: usize,
    pub approx: bool,
    pub ms: f64,
    pub items: Vec<Item>,
    /// "service" | "local" | "building"
    pub mode: &'static str,
    pub error: Option<String>,
    /// how many of `items` were found by their contents
    pub inside: usize,
}

#[derive(Default)]
pub struct Local {
    pub idx: RwLock<Option<Index>>,
    pub building: AtomicBool,
    pub content: RwLock<ContentIndex>,
    /// e.g. "Reading documents… 120 of 400" / "312 documents readable"
    pub content_status: Mutex<String>,
    pub content_running: AtomicBool,
}

/// Folders a normal user cares about; AppData etc. are left to the service.
/// The signed-in user's profile first, then any other profile on this PC whose folders this user
/// can open (an old account after a rename / a new laptop user). Others' private profiles are
/// unreadable by Windows' own permissions and so are left out by themselves.
pub fn user_roots() -> Vec<PathBuf> {
    static ROOTS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let mut homes = vec![home.clone()];
        if let Some(Ok(rd)) = home.parent().map(std::fs::read_dir) {
            for e in rd.flatten() {
                let p = e.path();
                let n = e.file_name().to_string_lossy().to_lowercase();
                // TEMP / TEMP.<user> / TEMP.<user>.001: throw-away profiles Windows makes when a
                // sign-in goes wrong — not anyone's real files
                if p == home || n == "temp" || n.starts_with("temp.") || ["public", "default", "default user", "all users", "defaultapppool"].contains(&n.as_str()) { continue; }
                if p.is_dir() && std::fs::read_dir(p.join("Desktop")).is_ok() { homes.push(p); }
            }
        }
        homes.iter()
            .flat_map(|h| ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "OneDrive"].map(|d| h.join(d)))
            .filter(|p| p.is_dir() && std::fs::read_dir(p).is_ok())
            .collect()
    }).clone()
}

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn")
}

pub fn build_local(local: Arc<Local>) {
    if local.building.swap(true, Ordering::SeqCst) { return; }
    std::thread::spawn(move || {
        // last run's copy first (opens instantly), then a fresh walk replaces it
        let snap = data_dir().join("local.swix");
        if local.idx.read().unwrap().is_none() {
            if let Ok(old) = sortwyn_index::snapshot::load(&snap) { *local.idx.write().unwrap() = Some(old); }
        }
        let mut all = Index::default();
        for r in user_roots() { all.merge(walk::index_folder(&r).0); }
        let _ = std::fs::create_dir_all(data_dir());
        let _ = sortwyn_index::snapshot::save(&all, &snap);
        *local.idx.write().unwrap() = Some(all);
        local.building.store(false, Ordering::SeqCst);
    });
}

/// Loads the saved content index, then keeps it fresh in the background (every 15 minutes).
/// `roots` is read each round so Settings changes apply on the next pass.
pub fn start_content(local: Arc<Local>, roots: impl Fn() -> Vec<PathBuf> + Send + 'static) {
    if local.content_running.swap(true, Ordering::SeqCst) { return; }
    std::thread::spawn(move || {
        let file = data_dir().join("content.idx");
        if let Ok(ci) = ContentIndex::load(&file) {
            *local.content_status.lock().unwrap() = format!("{} documents readable", ci.len());
            *local.content.write().unwrap() = ci;
        }
        loop {
            // work on a copy so searches keep using the current index while documents are read
            let mut work = ContentIndex::load(&file).unwrap_or_default();
            let (l2, l3, f2) = (local.clone(), local.clone(), file.clone());
            let st = work.refresh_with_checkpoints(&roots(), move |s| {
                *l2.content_status.lock().unwrap() = format!("Reading documents… {} checked so far", s.reused + s.extracted + s.failed);
            }, move |part| {
                let _ = std::fs::create_dir_all(data_dir());
                let _ = part.save(&f2);
                *l3.content.write().unwrap() = part; // searchable now, not only at the end
            });
            let _ = std::fs::create_dir_all(data_dir());
            let _ = work.save(&file);
            *local.content_status.lock().unwrap() = format!("{} documents readable ({} read by OCR this pass)", work.len(), st.ocr);
            *local.content.write().unwrap() = work;
            std::thread::sleep(Duration::from_secs(15 * 60));
        }
    });
}

fn parse_sort(s: &str) -> Sort {
    match s { "path" => Sort::Path, "size" => Sort::Size, "date" => Sort::Date, _ => Sort::Name }
}

fn empty(mode: &'static str, error: Option<String>) -> SearchOut {
    SearchOut { total: 0, approx: false, ms: 0.0, items: vec![], mode, error, inside: 0 }
}

/// Adds documents whose text matches, after the name results (no duplicates), honouring the
/// query's other filters (ext:, size:, dm:, path: …).
fn add_inside(local: &Local, q: &str, out: &mut SearchOut, limit: usize) {
    let Ok(query) = Query::parse(q) else { return };
    let terms = query.text_terms();
    if terms.is_empty() { return; }
    let ci = local.content.read().unwrap();
    let seen: std::collections::HashSet<String> = out.items.iter().map(|i| i.path.to_lowercase()).collect();
    for h in ci.search(&terms, 400) {
        if out.items.len() >= limit { break; }
        let d = &ci.docs[h.doc as usize];
        if seen.contains(&d.path.to_lowercase()) { continue; }
        let name = d.path.rsplit('\\').next().unwrap_or(&d.path).to_string();
        if !query.matches_file(&name, &d.path, d.size, d.mtime, false) { continue; }
        if !std::path::Path::new(&d.path).exists() { continue; } // deleted since the last pass
        out.items.push(Item { path: d.path.clone(), name, size: d.size, mtime: d.mtime, dir: false, inside: true, snippet: Some(h.snippet) });
        out.inside += 1;
        out.total += 1;
    }
}

pub fn run(local: &Arc<Local>, q: String, limit: usize, sort: &str, desc: bool) -> SearchOut {
    let limit = limit.clamp(1, sortwyn_proto::MAX_LIMIT);
    if q.trim().is_empty() { return empty("service", None); }
    let t = Instant::now();
    let mut out = match call(&Request::Search { q: q.clone(), limit, sort: parse_sort(sort), desc, hidden: true }) {
        Ok(Reply::Results { total, approx, ms, items }) => SearchOut { total, approx, ms, items, mode: "service", error: None, inside: 0 },
        Ok(Reply::Error { message }) => return empty("service", Some(message)),
        _ => {
            // fallback: local index of the user's folders
            let guard = local.idx.read().unwrap();
            let Some(idx) = guard.as_ref() else {
                drop(guard);
                build_local(local.clone());
                let mut o = empty("building", None);
                add_inside(local, &q, &mut o, limit);
                return o;
            };
            let query = match Query::parse(&q) { Ok(x) => x, Err(e) => return empty("local", Some(e.0)) };
            let sort = match sort { "path" => SortBy::Path, "size" => SortBy::Size, "date" => SortBy::Date, _ => SortBy::Name };
            let (rows, total) = query.run(idx, &SearchOptions { limit, sort, descending: desc, include_hidden: true });
            let items = rows.iter().map(|r| {
                let e = idx.entry(*r);
                Item { path: idx.path(*r), name: e.name.to_string(), size: e.size, mtime: e.mtime, dir: e.is_dir(), inside: false, snippet: None }
            }).collect();
            SearchOut { total, approx: false, ms: 0.0, items, mode: "local", error: None, inside: 0 }
        }
    };
    add_inside(local, &q, &mut out, limit);
    out.ms = t.elapsed().as_secs_f64() * 1000.0;
    out
}
