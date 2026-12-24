//! Exact duplicate files (plan §16, P5): same size → same first 64 KB → same whole content
//! (xxh3-128). Copies go to the Recycle Bin only, and only after both files are checked again.
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::protect;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DupFile { pub path: String, pub mtime: i64, pub keep: bool }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: usize, pub size: u64, pub hash: String, pub files: Vec<DupFile>,
    /// every extra copy looks like a copy (copy-style name, or in Downloads/Temp): safe to pre-tick.
    /// Otherwise the copies may be on purpose (a release folder next to a build folder …).
    pub sure: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report { pub groups: Vec<Group>, pub files_seen: usize, pub hashed: usize, pub wasted: u64, pub skipped_cloud: usize }

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_REPARSE: u32 = 0x400;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_PINNED_NO: u32 = 0x0040_0000; // RECALL_ON_DATA_ACCESS: cloud-only, reading downloads it
const ATTR_RECALL_OPEN: u32 = 0x0004_0000;

fn walk(dir: &Path, min: u64, out: &mut Vec<(PathBuf, u64, i64)>, cloud: &mut usize, depth: usize) {
    if depth > 40 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let a = md.file_attributes();
        if a & (ATTR_HIDDEN | ATTR_SYSTEM | ATTR_REPARSE) != 0 { continue; }
        let p = e.path();
        if md.is_dir() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n == "node_modules" || n == ".git" || n == "$recycle.bin" { continue; }
            if protect::system_place(&p.join("x")) { continue; }
            walk(&p, min, out, cloud, depth + 1);
        } else if md.len() >= min {
            if a & (ATTR_OFFLINE | ATTR_PINNED_NO | ATTR_RECALL_OPEN) != 0 { *cloud += 1; continue; }
            let mt = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            out.push((p, md.len(), mt));
        }
    }
}

fn hash(p: &Path, limit: Option<u64>) -> Option<u128> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut left = limit.unwrap_or(u64::MAX);
    while left > 0 {
        let want = buf.len().min(left.min(usize::MAX as u64) as usize);
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 { break; }
        h.update(&buf[..n]);
        left -= n as u64;
    }
    Some(h.digest128())
}

/// Which copy to keep: a copy-looking name loses first, then a Downloads/Temp place, then the
/// newer file, then the longer path.
fn keep_score(p: &str, mtime: i64) -> (u8, u8, i64, usize) {
    let l = p.to_lowercase();
    let name = l.rsplit('\\').next().unwrap_or("");
    let copy_name = name.contains(" - copy") || name.contains(" copy.") || !name.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        || name.split('(').skip(1).any(|s| s.split(')').next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())));
    let temp_place = l.contains(r"\downloads\") || l.contains(r"\temp\") || l.contains(r"\appdata\");
    (copy_name as u8, temp_place as u8, mtime, p.len())
}

pub fn find(roots: &[PathBuf], min_size: u64) -> Report {
    let mut files = vec![];
    let mut r = Report::default();
    for root in roots { walk(root, min_size.max(1), &mut files, &mut r.skipped_cloud, 0); }
    // the same file reached through two roots counts once
    let mut seen = std::collections::HashSet::new();
    files.retain(|(p, _, _)| seen.insert(p.to_string_lossy().to_lowercase()));
    r.files_seen = files.len();
    let mut by_size: HashMap<u64, Vec<(PathBuf, i64)>> = HashMap::new();
    for (p, s, m) in files { by_size.entry(s).or_default().push((p, m)); }
    let mut groups = vec![];
    for (size, list) in by_size.into_iter().filter(|(_, l)| l.len() > 1) {
        let mut by_head: HashMap<u128, Vec<(PathBuf, i64)>> = HashMap::new();
        for (p, m) in list { if let Some(h) = hash(&p, Some(64 * 1024)) { r.hashed += 1; by_head.entry(h).or_default().push((p, m)); } }
        for (_, l) in by_head.into_iter().filter(|(_, l)| l.len() > 1) {
            let mut by_full: HashMap<u128, Vec<(PathBuf, i64)>> = HashMap::new();
            for (p, m) in l {
                let h = if size <= 64 * 1024 { hash(&p, Some(64 * 1024)) } else { hash(&p, None) };
                if let Some(h) = h { by_full.entry(h).or_default().push((p, m)); }
            }
            for (h, l) in by_full.into_iter().filter(|(_, l)| l.len() > 1) {
                let mut fs: Vec<DupFile> = l.into_iter().map(|(p, m)| DupFile { path: p.to_string_lossy().into(), mtime: m, keep: false }).collect();
                fs.sort_by_key(|f| keep_score(&f.path, f.mtime));
                fs[0].keep = true;
                let sure = fs.iter().skip(1).all(|f| { let s = keep_score(&f.path, f.mtime); s.0 == 1 || s.1 == 1 });
                r.wasted += size * (fs.len() as u64 - 1);
                groups.push(Group { id: 0, size, hash: format!("{h:032x}"), files: fs, sure });
            }
        }
    }
    groups.sort_by(|a, b| (b.size * (b.files.len() as u64 - 1)).cmp(&(a.size * (a.files.len() as u64 - 1))));
    for (i, g) in groups.iter_mut().enumerate() { g.id = i; }
    r.groups = groups;
    r
}

#[derive(Debug, Serialize, Default)]
pub struct RecycleReport { pub recycled: usize, pub freed: u64, pub refused: Vec<(String, String)> }

/// `pairs`: (copy to recycle, the copy that is kept). Each pair is checked again right now: both
/// exist, are different files, same size and same content. Then the copy goes to the Recycle Bin.
pub fn recycle(pairs: &[(String, String)]) -> RecycleReport {
    let mut rep = RecycleReport::default();
    for (gone, kept) in pairs {
        let (g, k) = (Path::new(gone), Path::new(kept));
        let why = if gone.eq_ignore_ascii_case(kept) { Some("same path as the kept copy") }
            else if !k.is_file() { Some("the copy to keep is gone, so this one stays") }
            else if !g.is_file() { Some("already gone") }
            else if protect::system_place(g) { Some("Windows/program folder") }
            else {
                let (gm, km) = (std::fs::metadata(g).ok(), std::fs::metadata(k).ok());
                match (gm, km) {
                    (Some(a), Some(b)) if a.len() == b.len() && hash(g, None).is_some() && hash(g, None) == hash(k, None) => None,
                    _ => Some("changed since the scan — not identical any more"),
                }
            };
        if let Some(w) = why { rep.refused.push((gone.clone(), w.into())); continue; }
        let size = std::fs::metadata(g).map(|m| m.len()).unwrap_or(0);
        match to_recycle_bin(g) {
            Ok(()) => { rep.recycled += 1; rep.freed += size; }
            Err(e) => rep.refused.push((gone.clone(), e)),
        }
    }
    rep
}

pub fn to_recycle_bin(p: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    // double-NUL-terminated list
    let w: Vec<u16> = p.as_os_str().encode_wide_chain();
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = w.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted != 0 { return Err(format!("Windows could not recycle it (code {r})")); }
    if p.exists() { return Err("still there after recycling".into()); }
    Ok(())
}

trait WideChain { fn encode_wide_chain(&self) -> Vec<u16>; }
impl WideChain for std::ffi::OsStr {
    fn encode_wide_chain(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain([0u16, 0u16]).collect()
    }
}
