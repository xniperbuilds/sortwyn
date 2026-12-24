//! Auto mode (plan §5.1, §17, audit A1/A2): for the folders the user chose, move files after they
//! have been left alone for the chosen wait (never less than 10 minutes), only top-level, never a
//! file the user once put back with Undo. By default only the files Sortwyn is sure about
//! (confidence >= 0.85); "everything" also moves files placed by their type alone. Each pass that
//! moves something is one batch (one Undo).
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::journal::Journal;
use crate::plan::{self, ApplyReport};
use crate::protect;

#[derive(Debug, Clone)]
pub struct AutoFolder { pub folder: PathBuf, pub root: PathBuf }

/// Name of the folder made inside each watched folder in "inside" mode.
pub const INSIDE_NAME: &str = "Sortwyn";

/// `into`: "same" = new folders right inside each watched folder (Downloads\Pictures),
/// "inside" = one Sortwyn folder inside each (Downloads\Sortwyn\Pictures),
/// anything else = the user's Sortwyn folder (%USERPROFILE%\Sortwyn).
pub fn folders(watch: &[String], into: &str) -> Vec<AutoFolder> {
    watch.iter().map(PathBuf::from).filter(|p| p.is_dir())
        .map(|f| AutoFolder {
            root: match into { "same" => f.clone(), "inside" => f.join(INSIDE_NAME), _ => plan::default_root() },
            folder: f,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct AutoOptions {
    /// how long a file must have been left alone (raised to the 10-minute floor)
    pub wait: Duration,
    /// false = only sure files; true = every file that has a place (also by type alone)
    pub everything: bool,
    /// also sort the files inside mixed folders, each within its own folder (deep::plan_inside)
    pub inside_folders: bool,
    /// folders the user said Sortwyn must never touch (nothing in or below them moves)
    pub exclude: Vec<PathBuf>,
}

fn excluded(p: &Path, ex: &[PathBuf]) -> bool { ex.iter().any(|x| p.starts_with(x)) }

impl Default for AutoOptions {
    fn default() -> Self { AutoOptions { wait: protect::SETTLE, everything: false, inside_folders: false, exclude: vec![] } }
}

fn old_enough(p: &Path, now: SystemTime, wait: Duration) -> bool {
    let m = std::fs::metadata(p);
    let changed = m.as_ref().ok().and_then(|m| m.modified().ok());
    // a download keeps the time it finished; a copied-in file may carry an old time, so the
    // newer of "modified" and "created" (when it arrived here) counts
    let arrived = m.ok().and_then(|m| m.created().ok());
    let t = match (changed, arrived) { (Some(a), Some(b)) => a.max(b), (Some(a), None) | (None, Some(a)) => a, _ => return false };
    now.duration_since(t).unwrap_or_default() >= wait.max(protect::SETTLE)
}

/// One pass over every auto folder. Returns (folder, batch) for each folder where something moved.
pub fn pass(j: &Journal, list: &[AutoFolder], now: SystemTime, opts: &AutoOptions) -> Vec<(PathBuf, ApplyReport)> {
    let mut out = vec![];
    for af in list {
        let p = plan::scan(&af.folder, &af.root, now);
        let items: Vec<_> = p.suggestions.into_iter()
            .filter(|s| (s.auto || opts.everything) && !s.is_folder && !excluded(Path::new(&s.src), &opts.exclude))
            .filter(|s| !j.is_kept(Path::new(&s.src)) && old_enough(Path::new(&s.src), now, opts.wait))
            .collect();
        if !items.is_empty() {
            if let Ok(r) = plan::apply(j, &af.root, &items, "auto") {
                if r.moved > 0 { out.push((af.folder.clone(), r)); }
            }
        }
        if opts.inside_folders {
            let mut exclude = opts.exclude.clone();
            if af.root != af.folder && af.root.starts_with(&af.folder) { exclude.push(af.root.clone()); }
            let inner: Vec<_> = crate::deep::plan_inside(&af.folder, &exclude, now).suggestions.into_iter()
                .filter(|s| (s.auto || opts.everything) && !s.is_folder)
                .filter(|s| !j.is_kept(Path::new(&s.src)) && old_enough(Path::new(&s.src), now, opts.wait))
                .collect();
            if !inner.is_empty() {
                if let Ok(r) = plan::apply(j, &af.folder, &inner, "auto-inside") {
                    if r.moved > 0 { out.push((af.folder.clone(), r)); }
                }
            }
        }
    }
    out
}
