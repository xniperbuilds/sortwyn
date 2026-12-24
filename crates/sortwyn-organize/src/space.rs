//! Free space (plan §16): a disk map (which folders take the room) and a safe junk finder.
//! Junk only ever goes to the Recycle Bin, and each item is checked again right before.
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::protect;

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_REPARSE: u32 = 0x400;

// ---------------- disk map ----------------

/// Sizes of every folder under one root, from a single walk; drilling down is then instant.
#[derive(Default)]
pub struct SizeMap { pub root: PathBuf, dirs: HashMap<PathBuf, (u64, u64)>, kids: HashMap<PathBuf, Vec<(PathBuf, bool, u64)>>, pub unreadable: usize }

#[derive(Serialize, Clone)]
pub struct Slice { pub name: String, pub path: String, pub size: u64, pub files: u64, pub dir: bool }

impl SizeMap {
    pub fn build(root: &Path) -> SizeMap {
        let mut m = SizeMap { root: root.to_path_buf(), ..Default::default() };
        m.walk(root, 0);
        m
    }
    fn walk(&mut self, dir: &Path, depth: usize) -> (u64, u64) {
        let (mut size, mut files) = (0u64, 0u64);
        let mut kids = vec![];
        match std::fs::read_dir(dir) {
            Err(_) => self.unreadable += 1,
            Ok(rd) => for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                let p = e.path();
                if md.file_attributes() & ATTR_REPARSE != 0 { continue; } // junctions: counted where they really live
                if md.is_dir() {
                    if depth > 60 { continue; }
                    let (s, f) = self.walk(&p, depth + 1);
                    size += s; files += f;
                    kids.push((p, true, s));
                } else {
                    // on-disk files only; an online-only cloud file takes no room here
                    let sz = if md.file_attributes() & 0x0040_0000 != 0 { 0 } else { md.len() };
                    size += sz; files += 1;
                    kids.push((p, false, sz));
                }
            },
        }
        self.dirs.insert(dir.to_path_buf(), (size, files));
        self.kids.insert(dir.to_path_buf(), kids);
        (size, files)
    }
    pub fn total(&self) -> (u64, u64) { self.dirs.get(&self.root).copied().unwrap_or_default() }
    /// The biggest things directly inside `dir` (folders and files), largest first.
    pub fn children(&self, dir: &Path, limit: usize) -> Vec<Slice> {
        let mut v: Vec<Slice> = self.kids.get(dir).map(|k| k.iter().map(|(p, d, s)| Slice {
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: p.to_string_lossy().into_owned(), size: *s, dir: *d,
            files: if *d { self.dirs.get(p).map(|x| x.1).unwrap_or(0) } else { 1 },
        }).collect()).unwrap_or_default();
        v.sort_by(|a, b| b.size.cmp(&a.size));
        // many tiny files at one level: show the big ones and one "everything else" line
        if v.len() > limit {
            let rest: Vec<Slice> = v.split_off(limit);
            v.push(Slice { name: format!("{} smaller items", rest.len()), path: String::new(), size: rest.iter().map(|s| s.size).sum(), files: rest.iter().map(|s| s.files).sum(), dir: false });
        }
        v
    }
    pub fn size_of(&self, dir: &Path) -> Option<(u64, u64)> { self.dirs.get(dir).copied() }
}

// ---------------- junk ----------------

#[derive(Serialize, Clone, Debug, PartialEq)]
pub enum JunkKind { OldInstaller, PartialDownload, TempFile, EmptyFolder }

impl JunkKind {
    pub fn label(&self) -> &'static str {
        match self {
            JunkKind::OldInstaller => "Installers downloaded more than 30 days ago",
            JunkKind::PartialDownload => "Unfinished downloads (older than 2 days)",
            JunkKind::TempFile => "Temporary files older than 7 days",
            JunkKind::EmptyFolder => "Empty folders (not ticked: some apps keep empty folders)",
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Junk { pub path: String, pub size: u64, pub kind: JunkKind, pub mtime: i64 }

fn age(md: &std::fs::Metadata, now: SystemTime) -> Duration { md.modified().ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default() }
const DAY: u64 = 86_400;

fn user_temp() -> Option<PathBuf> { std::env::var_os("TEMP").map(PathBuf::from).filter(|p| p.to_string_lossy().to_lowercase().contains(r"\appdata\local\temp")) }
fn downloads() -> PathBuf { std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads") }

/// What kind of junk `path` is right now (None = not junk). Used to find it and again before removing.
pub fn classify(path: &Path, now: SystemTime) -> Option<JunkKind> {
    let md = std::fs::symlink_metadata(path).ok()?;
    let a = md.file_attributes();
    if a & (ATTR_SYSTEM | ATTR_REPARSE) != 0 { return None; }
    let l = path.to_string_lossy().to_lowercase();
    let in_temp = user_temp().is_some_and(|t| path.starts_with(&t));
    if !in_temp && protect::system_place(path) { return None; }
    if md.is_dir() {
        if in_temp || a & ATTR_HIDDEN != 0 { return None; }
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        if name.starts_with('.') || name == "node_modules" { return None; }
        let empty = std::fs::read_dir(path).ok()?.next().is_none();
        // a folder made a moment ago may be about to be used
        return (empty && age(&md, now) > Duration::from_secs(DAY)).then_some(JunkKind::EmptyFolder);
    }
    let ext = l.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let in_downloads = path.starts_with(downloads());
    if in_temp && age(&md, now) > Duration::from_secs(7 * DAY) { return Some(JunkKind::TempFile); }
    if in_downloads && ["crdownload", "part", "partial", "download", "opdownload"].contains(&ext) && age(&md, now) > Duration::from_secs(2 * DAY) { return Some(JunkKind::PartialDownload); }
    if in_downloads && ["exe", "msi", "msix", "msixbundle", "appx"].contains(&ext) && age(&md, now) > Duration::from_secs(30 * DAY) { return Some(JunkKind::OldInstaller); }
    None
}

/// Looks in Downloads (installers, unfinished downloads), the user's Temp folder, and for empty
/// folders inside `roots`.
pub fn find_junk(roots: &[PathBuf], now: SystemTime) -> Vec<Junk> {
    let mut out = vec![];
    let push = |p: &Path, out: &mut Vec<Junk>| {
        if let Some(k) = classify(p, now) {
            let md = std::fs::symlink_metadata(p).ok();
            let mt = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            out.push(Junk { path: p.to_string_lossy().into(), size: md.filter(|m| m.is_file()).map(|m| m.len()).unwrap_or(0), kind: k, mtime: mt });
        }
    };
    fn walk(d: &Path, depth: usize, f: &mut dyn FnMut(&Path, bool)) {
        if depth > 30 { return; }
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() { continue; }
            if ft.is_dir() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n == "node_modules" || n == ".git" || n.starts_with('.') { continue; }
                walk(&p, depth + 1, f);
                f(&p, true);
            } else { f(&p, false); }
        }
    }
    walk(&downloads(), 0, &mut |p, dir| if !dir { push(p, &mut out) });
    if let Some(t) = user_temp() {
        if let Ok(rd) = std::fs::read_dir(&t) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file() { push(&p, &mut out); }
                // whole old sub-folders of Temp are left alone: apps keep state there
            }
        }
    }
    // empty folders: only near the top of the user's own folders (Documents\Old stuff), never deep
    // inside an app's or a project's tree — apps keep empty folders on purpose (presets, inbox …)
    for r in roots {
        let Ok(rd) = std::fs::read_dir(r) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !e.file_type().is_ok_and(|t| t.is_dir()) || protect::project_marker(&p, Some(r)).is_some() { continue; }
            push(&p, &mut out);
            let Ok(rd2) = std::fs::read_dir(&p) else { continue };
            for e2 in rd2.flatten() {
                let p2 = e2.path();
                if e2.file_type().is_ok_and(|t| t.is_dir()) && protect::project_marker(&p2, Some(r)).is_none() { push(&p2, &mut out); }
            }
        }
    }
    // a folder that only becomes empty once its empty sub-folders go is found next time
    let mut seen = std::collections::HashSet::new();
    out.retain(|j| seen.insert(j.path.to_lowercase()));
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out
}

#[derive(Serialize, Default, Debug)]
pub struct CleanReport { pub removed: usize, pub freed: u64, pub skipped: Vec<(String, String)> }

/// Each path is classified again now; files go to the Recycle Bin, empty folders are removed
/// (only while still empty).
pub fn clean(paths: &[String], roots: &[PathBuf], now: SystemTime) -> CleanReport {
    let mut r = CleanReport::default();
    for p in paths {
        let path = Path::new(p);
        match classify(path, now) {
            None => r.skipped.push((p.clone(), "not junk any more (changed, in use or gone)".into())),
            // the same limits as finding: at most two levels inside one of the user's folders, no project
            Some(JunkKind::EmptyFolder) if !roots.iter().any(|r| path.starts_with(r) && path.strip_prefix(r).map_or(0, |x| x.components().count()) <= 2 && protect::project_marker(path, Some(r)).is_none()) =>
                r.skipped.push((p.clone(), "too deep inside a folder to judge safely".into())),
            Some(JunkKind::EmptyFolder) => match std::fs::remove_dir(path) { Ok(()) => r.removed += 1, Err(e) => r.skipped.push((p.clone(), e.to_string())) },
            Some(_) => {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                match crate::dupes::to_recycle_bin(path) { Ok(()) => { r.removed += 1; r.freed += size; } Err(e) => r.skipped.push((p.clone(), e)) }
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_map_adds_up() {
        // not under %TEMP%: Temp has its own rules
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join(format!("sw_space_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a").join("b")).unwrap();
        std::fs::write(base.join("a").join("b").join("x.bin"), vec![0u8; 3000]).unwrap();
        std::fs::write(base.join("a").join("y.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(base.join("z.bin"), vec![0u8; 500]).unwrap();
        let m = SizeMap::build(&base);
        assert_eq!(m.total(), (4500, 3));
        let top = m.children(&base, 10);
        assert_eq!((top[0].name.as_str(), top[0].size, top[0].files), ("a", 4000, 2));
        assert_eq!(m.children(&base.join("a"), 1).last().unwrap().name, "1 smaller items");
        // empty folder older than a day is junk; a fresh one is not
        std::fs::create_dir_all(base.join("empty")).unwrap();
        assert_eq!(classify(&base.join("empty"), SystemTime::now()), None);
        assert_eq!(classify(&base.join("empty"), SystemTime::now() + Duration::from_secs(2 * DAY)), Some(JunkKind::EmptyFolder));
        assert_eq!(classify(&base.join("a"), SystemTime::now() + Duration::from_secs(2 * DAY)), None, "not empty");
        let _ = std::fs::remove_dir_all(&base);
    }
}
