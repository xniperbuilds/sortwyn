//! Folders to leave alone: after "Yes, organize automatically", Sortwyn lists the
//! folders in Downloads / Desktop and ticks the ones that look like work to keep exactly as it is
//! — a code project, an app or website, or a folder that holds such projects (like a workspace
//! with many repos). The user can untick or add more; Auto never touches anything inside them.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::protect;

#[derive(Debug, Clone, Serialize)]
pub struct Candidate { pub path: String, pub name: String, pub leave: bool, pub why: String, pub files: usize }

const APP_EXT: &[&str] = &["html", "htm", "css", "js", "ts", "tsx", "jsx", "py", "rs", "go", "java", "kt", "cs", "cpp", "php", "rb", "dart", "vue", "svelte", "exe", "dll", "apk", "aab", "sln", "csproj", "iss"];

/// What makes `dir` (or something up to two levels inside it) project-like, if anything.
fn projectish(dir: &Path, depth: usize, budget: &mut usize) -> Option<String> {
    // only this folder itself (not its parents: a stray package.json in the user folder would
    // otherwise make everything look like a project)
    if let Some(m) = protect::project_marker(dir, Some(dir)) {
        return Some(if depth == 0 { format!("project ({m})") } else { format!("holds projects ({m} in {})", dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) });
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut code = 0;
    let mut subs = vec![];
    for e in rd.flatten() {
        if *budget == 0 { break; }
        *budget -= 1;
        let Ok(md) = e.metadata() else { continue };
        let n = e.file_name().to_string_lossy().to_lowercase();
        if md.is_dir() {
            if md.file_attributes() & 0x400 != 0 { continue; }
            if n == ".git" || n == "node_modules" || n == ".vscode" || n == ".idea" { return Some(format!("project ({n})")); }
            if depth < 2 { subs.push(e.path()); }
        } else if n.rsplit_once('.').is_some_and(|(_, x)| APP_EXT.contains(&x)) {
            code += 1;
        }
    }
    if code >= 2 { return Some(if depth == 0 { "app, website or code files".into() } else { format!("holds code ({})", dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) }); }
    for s in subs { if let Some(w) = projectish(&s, depth + 1, budget) { return Some(w); } }
    None
}

/// The folders directly inside each of `tops`, each with a suggested "leave alone" tick.
pub fn candidates(tops: &[PathBuf]) -> Vec<Candidate> {
    let mut out = vec![];
    for top in tops {
        let Ok(rd) = std::fs::read_dir(top) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if !md.is_dir() || md.file_attributes() & (0x2 | 0x4 | 0x400) != 0 { continue; }
            let name = e.file_name().to_string_lossy().into_owned();
            if crate::deep::OWN.contains(&name.to_lowercase().as_str()) { continue; } // Sortwyn's own output
            let p = e.path();
            let mut budget = 4000; // bounded: a huge folder is judged on what is seen first
            let why = projectish(&p, 0, &mut budget);
            let files = std::fs::read_dir(&p).map(|r| r.flatten().filter(|x| x.file_type().map(|t| t.is_file()).unwrap_or(false)).count()).unwrap_or(0);
            out.push(Candidate { path: p.to_string_lossy().into(), name, leave: why.is_some(), why: why.unwrap_or_default(), files });
        }
    }
    out.sort_by(|a, b| b.leave.cmp(&a.leave).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ticks_projects_and_workspaces() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join(format!("sw_leave_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mk = |rel: &str| { let p = base.join(rel); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, b"x").unwrap(); };
        mk("Desktop/MyApp/package.json");
        mk("Desktop/XniperBuilds/Riplox/Cargo.toml");        // a workspace of projects
        mk("Desktop/XniperBuilds/notes.txt");
        mk("Desktop/site/index.html");
        mk("Desktop/site/app.js");
        mk("Desktop/Old stuff/Invoice.pdf");
        mk("Desktop/Old stuff/photo.jpg");
        mk("Desktop/Invoices/2026/a.pdf");                  // Sortwyn's own output: not listed
        let c = candidates(&[base.join("Desktop")]);
        let get = |n: &str| c.iter().find(|x| x.name == n).unwrap();
        assert!(get("MyApp").leave && get("XniperBuilds").leave && get("site").leave, "{c:#?}");
        assert!(get("XniperBuilds").why.contains("Riplox"), "{}", get("XniperBuilds").why);
        assert!(!get("Old stuff").leave, "a plain messy folder is organized");
        assert!(!c.iter().any(|x| x.name == "Invoices"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
