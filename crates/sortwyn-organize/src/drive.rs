//! Drive Clean-up (plan §5.9): a whole messy drive (or folder) in one go. Walks the tree: a folder
//! that is one unit (album, season, movie …) moves whole and is not opened; a project folder is
//! left as it is; anything else is opened and its files are sorted. Everything lands in
//! `<drive>\Sortwyn\…` and the drive keeps its own journal in `<drive>\.sortwyn\`, so the
//! clean-up can be undone on any PC.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::folders::{classify_folder, FolderVerdict};
use crate::journal::Journal;
use crate::plan::{self, Plan, Skipped, Suggestion};
use crate::protect;

/// Where a drive's own history lives (hidden folder at the drive root).
pub fn journal_path(drive_root: &Path) -> PathBuf { drive_root.join(".sortwyn").join("journal.db") }

pub fn open_journal(drive_root: &Path) -> rusqlite::Result<Journal> {
    let dir = drive_root.join(".sortwyn");
    let _ = std::fs::create_dir_all(&dir);
    // hidden, without starting attrib.exe (that flashed a console window)
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        unsafe { let a = GetFileAttributesW(w.as_ptr()); if a != u32::MAX { SetFileAttributesW(w.as_ptr(), a | FILE_ATTRIBUTE_HIDDEN); } }
    }
    Journal::open(&journal_path(drive_root))
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DrivePlan {
    #[serde(flatten)]
    pub plan: Plan,
    /// destination folder -> how many items go there (the "after" picture)
    pub after: Vec<(String, usize)>,
    pub folders_scanned: usize,
    pub files_seen: usize,
}

/// `drive_root`: e.g. `E:\` or any folder treated as one. `dest`: where sorted things go.
pub fn plan_drive(drive_root: &Path, dest: &Path, now: SystemTime) -> DrivePlan { plan_drive_with(drive_root, dest, now, None) }

/// `layout`: "like my PC" — put each kind where this user keeps it on their own PC.
/// `dest == drive_root`: sort straight into the drive's root (D:\Documents …); the drive's
/// top-level library folders (Documents, Pictures …) then count as already sorted.
pub fn plan_drive_with(drive_root: &Path, dest: &Path, now: SystemTime, layout: Option<&crate::layout::Layout>) -> DrivePlan {
    let at_root = dest == drive_root;
    let mut out = DrivePlan { plan: Plan { root: dest.to_string_lossy().into(), ..Default::default() }, ..Default::default() };
    let own_hist = drive_root.join(".sortwyn");
    let mut stack: Vec<(PathBuf, usize)> = vec![(drive_root.to_path_buf(), 0)];
    let mut next_id = 0;
    while let Some((dir, depth)) = stack.pop() {
        if out.folders_scanned > 20_000 { break; }
        out.folders_scanned += 1;
        // 1) the files directly in this folder
        let p = plan::scan_with(&dir, dest, now, &plan::Options { text: None, folders: false, whole_drive: at_root, full_names: true });
        out.files_seen += p.suggestions.len() + p.skipped.len() + p.left_alone;
        out.plan.left_alone += p.left_alone;
        out.plan.skipped.extend(p.skipped);
        for mut s in p.suggestions {
            if let Some(t) = layout.and_then(|l| l.translate(&s.folder)) { s.dst_dir = dest.join(&t).to_string_lossy().into(); s.folder = t; }
            if Path::new(&s.src).parent() == Some(Path::new(&s.dst_dir)) { continue; } // already where it belongs
            s.id = next_id; next_id += 1; out.plan.suggestions.push(s);
        }
        // 2) its sub-folders: unit -> move whole; project -> keep; otherwise open it
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let sub = e.path();
            let Ok(md) = e.metadata() else { continue };
            if !md.is_dir() || sub == own_hist { continue; }
            if at_root {
                // the drive's own library folders are the sorted output in this mode
                let n = e.file_name().to_string_lossy().to_lowercase();
                if depth == 0 && crate::deep::OWN.contains(&n.as_str()) { continue; }
            } else if sub == dest || sub.starts_with(dest) { continue; }
            if protect::system_place(&sub.join("x")) { continue; }
            let name = e.file_name().to_string_lossy().into_owned();
            match classify_folder(&sub, false, now) {
                FolderVerdict::Move(d) => {
                    let dst_dir = dest.join(&d.folder);
                    out.plan.suggestions.push(Suggestion {
                        id: next_id, src: sub.to_string_lossy().into(), name, size: 0, dst_dir: dst_dir.to_string_lossy().into(),
                        folder: d.folder, reason: d.reason, confidence: d.confidence, auto: false, is_folder: true,
                    });
                    next_id += 1;
                }
                FolderVerdict::Keep(why) => out.plan.skipped.push(Skipped { src: sub.to_string_lossy().into(), name, why }),
                FolderVerdict::Ignore => {
                    let hidden = { use std::os::windows::fs::MetadataExt; md.file_attributes() & 0x6 != 0 };
                    if !hidden && depth < 12 { stack.push((sub, depth + 1)); }
                }
            }
        }
    }
    let mut after: std::collections::BTreeMap<String, usize> = Default::default();
    for s in &out.plan.suggestions { *after.entry(s.folder.clone()).or_default() += 1; }
    out.after = after.into_iter().collect();
    out.plan.suggestions.sort_by(|a, b| a.folder.cmp(&b.folder).then(a.name.cmp(&b.name)));
    out
}

/// Applies a drive plan with the drive's own journal (the batch is also undoable from that drive).
pub fn apply(drive_root: &Path, dest: &Path, items: &[Suggestion]) -> Result<plan::ApplyReport, String> {
    let j = open_journal(drive_root).map_err(|e| format!("cannot write the drive's history: {e}"))?;
    plan::apply(&j, dest, items, "drive-clean-up").map_err(|e| e.to_string())
}

/// Removes only the folders that the clean-up itself emptied: the old homes of moved items,
/// walking up while empty, never the drive root. Folders that were already empty stay.
pub fn tidy_emptied(drive_root: &Path, moved_from: &[PathBuf]) -> usize {
    let mut n = 0;
    for src in moved_from {
        let mut d = src.parent();
        while let Some(dir) = d {
            if dir == drive_root || !dir.starts_with(drive_root) { break; }
            if std::fs::remove_dir(dir).is_err() { break; } // only succeeds when empty
            n += 1;
            d = dir.parent();
        }
    }
    n
}
