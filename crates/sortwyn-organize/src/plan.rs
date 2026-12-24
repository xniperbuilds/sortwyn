//! Scan a folder -> list of suggestions (what would move where, and why), and apply a chosen list.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::classify::classify;
use crate::journal::Journal;
use crate::mover;
use crate::protect;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Suggestion {
    pub id: usize,
    pub src: String,
    pub name: String,
    pub size: u64,
    /// absolute destination folder (inside the organize root)
    pub dst_dir: String,
    /// relative to the root, for display: `Pictures\Screenshots\2026-12`
    pub folder: String,
    pub reason: String,
    pub confidence: f32,
    /// Auto mode would move it by itself (confidence >= AUTO)
    pub auto: bool,
    /// A whole folder moved as one unit (album, season, movie, software).
    #[serde(default)]
    pub is_folder: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Skipped { pub src: String, pub name: String, pub why: String }

#[derive(Debug, Clone, Serialize, Default)]
pub struct Plan { pub root: String, pub suggestions: Vec<Suggestion>, pub skipped: Vec<Skipped>, pub left_alone: usize }

pub const AUTO: f32 = 0.85;

fn ym_of(t: SystemTime) -> (i32, u32) {
    let secs = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    // civil from days since 1970 (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

/// Inside a folder like Downloads the library level adds nothing: `Documents\Invoices\2026` ->
/// `Invoices\2026`, `Pictures\Screenshots\…` -> `Screenshots\…`. A bare `Pictures` stays.
pub fn short(rel: &str) -> String {
    match rel.split_once('\\') {
        Some((head, rest)) if ["Documents", "Pictures", "Videos", "Music"].contains(&head) && !rest.is_empty() => rest.to_string(),
        _ => rel.to_string(),
    }
}

/// Top-level files of `folder` only (plan audit A2: never reach into sub-folders here).
pub fn scan(folder: &Path, root: &Path, now: SystemTime) -> Plan {
    scan_with(folder, root, now, &Options::default())
}

/// Extra sources for a scan.
#[derive(Default)]
pub struct Options<'a> {
    /// Text of a document from the "found inside" index, when the name says too little.
    pub text: Option<&'a dyn Fn(&Path) -> Option<String>>,
    /// Also suggest moving whole sub-folders (albums, seasons, movies, software). Never automatic.
    pub folders: bool,
    /// Sorting a whole drive into its own root (D:\Documents …): folders below the root are
    /// scanned too, and paths keep their library level.
    pub whole_drive: bool,
    /// Keep the library level (Pictures\Screenshots, Documents\Invoices) even in a Sortwyn folder
    /// right inside the scanned one: drives are sorted with the full layout ("like my PC").
    pub full_names: bool,
}

pub fn scan_with(folder: &Path, root: &Path, now: SystemTime, opt: &Options) -> Plan {
    let mut plan = Plan { root: root.to_string_lossy().into(), ..Default::default() };
    // "inside" mode (root == folder): Downloads\Invoices\2026 rather than Downloads\Documents\Invoices\2026.
    // A folder *below* the root is already organized output: never re-sort it.
    let inside = same_path(folder, root) && !opt.whole_drive;
    if !inside && !opt.whole_drive && folder.starts_with(root) { return plan; }
    // short names (Invoices\2026, Screenshots\…) also in a "Sortwyn" folder made right inside the
    // folder being tidied (Downloads\Sortwyn\Invoices\2026): the library level adds nothing there
    let short_names = !opt.full_names && inside || !opt.full_names && (root.parent().is_some_and(|p| same_path(p, folder)) && root.file_name().is_some_and(|n| n.eq_ignore_ascii_case(crate::auto::INSIDE_NAME)));
    let project = protect::project_marker(folder, None);
    let Ok(rd) = std::fs::read_dir(folder) else { return plan };
    let mut id = 0;
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if md.file_attributes() & 0x10 != 0 {
            if !opt.folders || project.is_some() { continue; }
            match crate::folders::classify_folder(&p, inside, now) {
                crate::folders::FolderVerdict::Move(d) => {
                    let rel = if short_names { short(&d.folder) } else { d.folder.clone() };
                    let dst_dir = root.join(&rel);
                    if dst_dir.starts_with(&p) || p.parent() == Some(dst_dir.as_path()) { continue; }
                    plan.suggestions.push(Suggestion {
                        id, src: p.to_string_lossy().into(), name, size: 0, dst_dir: dst_dir.to_string_lossy().into(),
                        folder: rel, reason: d.reason, confidence: d.confidence, auto: false, is_folder: true,
                    });
                    id += 1;
                }
                crate::folders::FolderVerdict::Keep(why) => plan.skipped.push(Skipped { src: p.to_string_lossy().into(), name, why }),
                crate::folders::FolderVerdict::Ignore => {}
            }
            continue;
        }
        if let Some(skip) = protect::check_file(&p, project.as_deref(), now) {
            plan.skipped.push(Skipped { src: p.to_string_lossy().into(), name, why: skip.why() });
            continue;
        }
        let ym = ym_of(md.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        let mut decision = classify(&name, ym);
        // name says only "a document" (or nothing useful): let the words inside decide
        if decision.as_ref().is_none_or(|d| d.rule == "kind") {
            if let Some(better) = opt.text.and_then(|f| f(&p)).and_then(|t| crate::classify::from_text(&name, &t, ym)) {
                decision = Some(better);
            }
        }
        let Some(d) = decision else {
            plan.left_alone += 1;
            continue;
        };
        let rel = if short_names { short(&d.folder) } else { d.folder.clone() };
        let dst_dir = root.join(&rel);
        if p.parent() == Some(dst_dir.as_path()) { continue; } // already in place
        plan.suggestions.push(Suggestion {
            id, src: p.to_string_lossy().into(), name, size: md.file_size(), dst_dir: dst_dir.to_string_lossy().into(),
            folder: rel, reason: d.reason, confidence: d.confidence, auto: d.confidence >= AUTO, is_folder: false,
        });
        id += 1;
    }
    plan.suggestions.sort_by(|a, b| a.folder.cmp(&b.folder).then(a.name.cmp(&b.name)));
    plan
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ApplyReport { pub batch: i64, pub moved: usize, pub failed: Vec<(String, String)> }

/// Moves the chosen suggestions as one batch (one Undo). Re-checks every file right before moving.
pub fn apply(j: &Journal, root: &Path, items: &[Suggestion], mode: &str) -> rusqlite::Result<ApplyReport> {
    let batch = j.new_batch(mode, root)?;
    let mut rep = ApplyReport { batch, ..Default::default() };
    let now = SystemTime::now();
    for s in items {
        let src = PathBuf::from(&s.src);
        // things change between "Scan" and "Apply": check again
        let project = src.parent().and_then(|d| protect::project_marker(d, None));
        let dst_dir = PathBuf::from(&s.dst_dir);
        let refuse = if s.is_folder {
                // same checks as the scan (project inside, newest file inside settled, …), done again now
                match crate::folders::classify_folder(&src, same_path(src.parent().unwrap_or(&src), root), now) {
                    _ if !src.is_dir() => Some("no longer a folder".to_string()),
                    crate::folders::FolderVerdict::Keep(why) => Some(why),
                    crate::folders::FolderVerdict::Ignore => Some("no longer looks like one unit".to_string()),
                    crate::folders::FolderVerdict::Move(_) if !mover::same_volume(&src, root) => Some("folders are only moved within the same drive".to_string()),
                    crate::folders::FolderVerdict::Move(_) => None,
                }
            }
            else if let Some(skip) = protect::check_file(&src, project.as_deref(), now) { Some(skip.why()) }
            else if mover::in_use(&src) { Some("open in another program".to_string()) }
            else if !dst_dir.starts_with(root) { Some("destination outside the organize folder".to_string()) }
            else { None };
        let id = j.begin(batch, &src, &dst_dir.join(&s.name), s.size, &s.reason)?;
        if let Some(why) = refuse {
            // recorded too, so the Timeline can say what was left and why
            j.failed(id, &why)?;
            rep.failed.push((s.name.clone(), why));
            continue;
        }
        match mover::move_into(&src, &dst_dir, &s.name, false) {
            Ok(m) => { j.done(id, &m.dst, m.hash)?; rep.moved += 1; }
            Err(e) => { j.failed(id, &e)?; rep.failed.push((s.name.clone(), e)); }
        }
    }
    Ok(rep)
}

/// Default organize root: `%USERPROFILE%\Sortwyn` (plan §17).
pub fn default_root() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\")).join("Sortwyn")
}
