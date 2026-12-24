//! "Like my PC": learn where the user keeps each kind of file on their own PC,
//! and use the same layout when sorting a drive. If their invoices live in
//! `Documents\Bills\2026` and screenshots in `Pictures\Shots`, a drive's invoices go to
//! `<dest>\Documents\Bills\<year>` and its screenshots to `<dest>\Pictures\Shots` — not to
//! Sortwyn's own defaults.
//!
//! How: every file in the user's own folders that Sortwyn can classify gives one vote:
//! "this kind of file (Sortwyn's folder, years written as {y}) lives in that folder (relative to
//! its root, years written as {y})". The most common folder wins when it has at least 3 files and
//! at least half of that kind's votes. Loose files at the top of Desktop/Downloads, Sortwyn's
//! own output, program and code folders do not vote.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::classify::classify;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    /// Sortwyn's folder for this kind, years as {y} / {ym}: `Documents\Invoices\{y}`
    pub kind: String,
    /// where the user keeps it, same tokens: `Documents\Bills\{y}`
    pub target: String,
    /// files that agreed, of all files of this kind
    pub votes: usize,
    pub of: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Layout { pub rules: Vec<Rule>, pub files_seen: usize, pub learned_at: i64 }

const MIN_VOTES: usize = 3;
const SKIP_DIRS: &[&str] = &["node_modules", ".git", "target", "dist", "build", "appdata", "$recycle.bin", "sortwyn", "venv", ".venv", "__pycache__"];

fn ym_of(t: SystemTime) -> (i32, u32) {
    // same civil-date maths as plan.rs (kept local: tiny and dependency-free)
    let secs = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32)
}

/// Writes a concrete year / year-month in a path as {y} / {ym}.
fn tokens(rel: &str, ym: (i32, u32)) -> String {
    let y = ym.0.to_string();
    let yms = format!("{}-{:02}", ym.0, ym.1);
    rel.split('\\').map(|s| if s == yms { "{ym}".to_string() } else if s == y { "{y}".to_string() } else { s.to_string() }).collect::<Vec<_>>().join("\\")
}

/// The year / year-month written in one of Sortwyn's folders (`Pictures\Screenshots\2026-03`).
fn ym_in(folder: &str) -> Option<(i32, u32)> {
    let mut ym = None;
    for s in folder.split('\\') {
        if s.len() == 7 { if let Some((y, m)) = s.split_once('-') { if let (Ok(y), Ok(m)) = (y.parse(), m.parse()) { return Some((y, m)); } } }
        if s.len() == 4 { if let Ok(y) = s.parse::<i32>() { if (1990..2100).contains(&y) { ym = Some((y, 1)); } } }
    }
    ym
}

/// `roots`: the user's own folders, each with the name its layout is written under
/// (`Documents` -> C:\Users\me\Documents …).
pub fn learn(roots: &[(String, PathBuf)], now: SystemTime) -> Layout {
    let mut votes: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut seen = 0usize;
    for (label, root) in roots {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let Ok(ft) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if ft.is_dir() {
                    if depth < 6 && !name.starts_with('.') && !SKIP_DIRS.contains(&name.to_lowercase().as_str()) { stack.push((e.path(), depth + 1)); }
                    continue;
                }
                if !ft.is_file() || depth == 0 { continue; } // loose files at the top did not choose a place
                seen += 1;
                let ym = e.metadata().ok().and_then(|m| m.modified().ok()).map(ym_of).unwrap_or(ym_of(now));
                let Some(d) = classify(&name, ym) else { continue };
                let Ok(rel) = dir.strip_prefix(root) else { continue };
                let target = format!("{label}\\{}", rel.to_string_lossy());
                // the date Sortwyn would write in its folder is the one to turn into {y}/{ym}
                let at = ym_in(&d.folder);
                let key = at.map(|v| tokens(&d.folder, v)).unwrap_or_else(|| d.folder.clone());
                let tgt = at.map(|v| tokens(&target, v)).unwrap_or(target);
                *votes.entry(key).or_default().entry(tgt).or_default() += 1;
            }
        }
    }
    let mut rules: Vec<Rule> = votes.into_iter().filter_map(|(kind, targets)| {
        let of: usize = targets.values().sum();
        let (target, n) = targets.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))?;
        (n >= MIN_VOTES && n * 2 >= of && target != kind).then_some(Rule { kind, target, votes: n, of })
    }).collect();
    rules.sort_by(|a, b| b.votes.cmp(&a.votes));
    Layout { rules, files_seen: seen, learned_at: now.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
}

impl Layout {
    /// Sortwyn's folder for a file (`Documents\Invoices\2025`) -> where this user would keep it
    /// (`Documents\Bills\2025`), or None to keep Sortwyn's own.
    pub fn translate(&self, folder: &str) -> Option<String> {
        let ym = ym_in(folder);
        let key = ym.map(|v| tokens(folder, v)).unwrap_or_else(|| folder.to_string());
        let r = self.rules.iter().find(|r| r.kind == key)?;
        let (y, m) = ym.unwrap_or((0, 0));
        Some(r.target.replace("{ym}", &format!("{y}-{m:02}")).replace("{y}", &y.to_string()))
    }
}

pub fn save(l: &Layout, p: &Path) -> std::io::Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    std::fs::write(p, serde_json::to_vec_pretty(l).unwrap_or_default())
}
pub fn load(p: &Path) -> Option<Layout> { std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn learns_the_users_own_places() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join(format!("sw_layout_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("Documents");
        let pics = base.join("Pictures");
        let mk = |p: PathBuf| { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(&p, b"x").unwrap(); };
        let y = ym_of(SystemTime::now()).0;
        for i in 0..4 { mk(docs.join("Bills").join(y.to_string()).join(format!("Invoice_{i}.pdf"))); }
        mk(docs.join("Misc").join("Invoice_odd.pdf"));
        for i in 0..3 { mk(pics.join("Shots").join(format!("Screenshot 2026-12-0{} 101010.png", i + 1))); }
        mk(docs.join("Loose CV.docx").with_file_name("Alex CV 2026.docx")); // top of Documents: no vote
        let l = learn(&[("Documents".into(), docs.clone()), ("Pictures".into(), pics.clone())], SystemTime::now());
        assert!(l.rules.iter().any(|r| r.kind == "Documents\\Invoices\\{y}" && r.target == "Documents\\Bills\\{y}" && r.votes == 4 && r.of == 5), "{:?}", l.rules);
        assert_eq!(l.translate("Documents\\Invoices\\2023").as_deref(), Some("Documents\\Bills\\2023"));
        assert!(l.translate("Documents\\CV").is_none(), "nothing learned for CVs: Sortwyn's own place");
        assert!(l.rules.iter().any(|r| r.target == "Pictures\\Shots"), "{:?}", l.rules);
        let _ = std::fs::remove_dir_all(&base);
    }
}
