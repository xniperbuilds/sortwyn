//! Tidy *inside* the folders of a watched folder: Desktop\Old laptop stuff with
//! PDFs, photos and installers mixed together gets its own sub-folders (Old laptop stuff\Invoices,
//! \Pictures …). Only folders that really are mixed, and never:
//!   - Sortwyn's own folders (Pictures, Invoices, Sortwyn …) — they are the sorted output;
//!   - project / app / website folders (a project marker, or any code, page or program file
//!     at their top: splitting index.html from its images breaks the page);
//!   - one-thing folders (an album, a season, a movie) — those stay whole;
//!   - hidden, system and linked folders.
//! Goes two levels down. Files move inside their own folder, never out of it.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::folders::{classify_folder, FolderVerdict};
use crate::plan::{self, Plan, Skipped};
use crate::protect;

pub const OWN: &[&str] = &[
    "pictures", "documents", "videos", "music", "archives", "software", "spreadsheets", "presentations", "books", "fonts",
    "design", "torrents", "invoices", "screenshots", "whatsapp", "camera", "shows", "movies", "cv", "finance", "personal",
    "study", "installers", "albums", "sortwyn", "statements", "receipts",
];
/// Any of these at a folder's top means it is a program, a website or code: keep it whole.
const APP_EXT: &[&str] = &[
    "html", "htm", "css", "js", "mjs", "ts", "tsx", "jsx", "json", "xml", "yml", "yaml", "toml", "py", "rb", "php", "java",
    "kt", "cs", "cpp", "c", "h", "go", "rs", "swift", "dart", "vue", "svelte", "sql", "exe", "dll", "sys", "msi", "bat",
    "cmd", "ps1", "sh", "ini", "cfg", "conf", "lock", "map", "wasm", "jar", "apk", "aab", "so", "dylib", "manifest",
];

#[derive(Debug, PartialEq)]
pub enum Why { Own, AppOrCode(String), OneThing(String), NotMixed, Empty }

/// Should the files directly inside `dir` be sorted into sub-folders of `dir`?
pub fn mixed(dir: &Path, now: SystemTime) -> Result<Plan, Why> {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if OWN.contains(&name.as_str()) { return Err(Why::Own); }
    // this folder itself only: plan_inside never walks into a project, so its parents are not one
    if let Some(m) = protect::project_marker(dir, Some(dir)) { return Err(Why::AppOrCode(m)); }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if let Some((_, ext)) = n.rsplit_once('.') {
                if APP_EXT.contains(&ext) && e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    return Err(Why::AppOrCode(format!("has {n}")));
                }
            }
        }
    }
    match classify_folder(dir, false, now) {
        FolderVerdict::Move(d) => return Err(Why::OneThing(d.reason)),
        FolderVerdict::Keep(why) => return Err(Why::AppOrCode(why)),
        FolderVerdict::Ignore => {}
    }
    let p = plan::scan(dir, dir, now);
    if p.suggestions.is_empty() { return Err(Why::Empty); }
    let mut kinds: Vec<&str> = p.suggestions.iter().map(|s| s.folder.split('\\').next().unwrap_or("")).collect();
    kinds.sort();
    kinds.dedup();
    // mixed = at least two kinds of thing, and at least three files to sort
    if kinds.len() < 2 || p.suggestions.len() < 3 { return Err(Why::NotMixed); }
    Ok(p)
}

/// Every mixed folder inside `top` (two levels down), as one plan. `exclude`: folders never to
/// enter (the Sortwyn output folder, folders the user said to leave alone). Suggestions keep
/// their own folder as destination.
pub fn plan_inside(top: &Path, exclude: &[PathBuf], now: SystemTime) -> Plan {
    let mut out = Plan { root: top.to_string_lossy().into(), ..Default::default() };
    let mut stack: Vec<(PathBuf, usize)> = vec![(top.to_path_buf(), 0)];
    let mut id = 0;
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.file_attributes() & (0x10) == 0 { continue; }
            if md.file_attributes() & (0x2 | 0x4 | 0x400) != 0 { continue; } // hidden, system, link
            if exclude.iter().any(|x| p.starts_with(x)) || protect::system_place(&p.join("x")) { continue; }
            let name = e.file_name().to_string_lossy().into_owned();
            match mixed(&p, now) {
                Ok(pl) => {
                    for mut s in pl.suggestions { s.id = id; id += 1; out.suggestions.push(s); }
                    out.skipped.extend(pl.skipped);
                    out.left_alone += pl.left_alone;
                }
                Err(Why::AppOrCode(w)) => { out.skipped.push(Skipped { src: p.to_string_lossy().into(), name, why: format!("App, website or code folder ({w})") }); continue; }
                Err(Why::OneThing(w)) => { out.skipped.push(Skipped { src: p.to_string_lossy().into(), name, why: format!("Kept whole: {w}") }); continue; }
                Err(Why::Own) => continue,
                Err(_) => {}
            }
            if depth < 1 { stack.push((p, depth + 1)); }
        }
    }
    out
}
