//! Free space page: disk map (one walk, then instant drill-down) and junk clean-up.
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use sortwyn_organize::space::{self, Junk, SizeMap, Slice};

static MAP: Mutex<Option<SizeMap>> = Mutex::new(None);

#[derive(Serialize)]
pub struct MapOut { pub root: String, pub path: String, pub size: u64, pub files: u64, pub unreadable: usize, pub items: Vec<Slice> }

fn out(m: &SizeMap, p: &PathBuf) -> Option<MapOut> {
    let (size, files) = m.size_of(p)?;
    Some(MapOut { root: m.root.to_string_lossy().into(), path: p.to_string_lossy().into(), size, files, unreadable: m.unreadable, items: m.children(p, 60) })
}

/// Measures everything under `root` (a drive or a folder).
#[tauri::command]
pub async fn space_scan(root: String) -> Result<MapOut, String> {
    let r = PathBuf::from(root.trim());
    if !r.is_dir() { return Err("That drive or folder is not available.".into()); }
    tauri::async_runtime::spawn_blocking(move || {
        let m = SizeMap::build(&r);
        let o = out(&m, &r).ok_or("Could not read it.")?;
        *MAP.lock().unwrap() = Some(m);
        Ok(o)
    }).await.map_err(|e| e.to_string())?
}

/// A folder inside the last measured root.
#[tauri::command]
pub fn space_open(path: String) -> Result<MapOut, String> {
    let g = MAP.lock().unwrap();
    let m = g.as_ref().ok_or("Measure a drive or folder first.")?;
    out(m, &PathBuf::from(path)).ok_or_else(|| "That folder is not part of the last measurement.".into())
}

#[derive(Serialize)]
pub struct JunkGroup { pub kind: String, pub label: &'static str, pub items: Vec<Junk>, pub size: u64 }

#[tauri::command]
pub async fn junk_find() -> Result<Vec<JunkGroup>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let all = space::find_junk(&crate::search::user_roots(), std::time::SystemTime::now());
        let mut groups: Vec<JunkGroup> = vec![];
        for j in all {
            let k = format!("{:?}", j.kind);
            match groups.iter_mut().find(|g| g.kind == k) {
                Some(g) => { g.size += j.size; g.items.push(j); }
                None => groups.push(JunkGroup { kind: k, label: j.kind.label(), size: j.size, items: vec![j] }),
            }
        }
        groups
    }).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn junk_clean(paths: Vec<String>) -> Result<space::CleanReport, String> {
    tauri::async_runtime::spawn_blocking(move || space::clean(&paths, &crate::search::user_roots(), std::time::SystemTime::now())).await.map_err(|e| e.to_string())
}
