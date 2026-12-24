//! Which Explorer view suits a folder (plan §7). Pure decision; the app applies it to open
//! Explorer windows and remembers what it did.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::classify::{kind_of, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// photos / videos: large icons (thumbnails)
    Pictures,
    /// music: details, by name
    Music,
    /// documents / mixed: details, newest first
    Documents,
    /// Downloads: details, newest first, grouped by date
    Downloads,
}

impl Look {
    pub fn label(self) -> &'static str {
        match self { Look::Pictures => "Large icons", Look::Music => "Details by name", Look::Documents => "Details, newest first", Look::Downloads => "Details grouped by date" }
    }
}

/// `downloads`: the user's Downloads folder. Looks only at the top of the folder (cheap: this
/// runs when a window opens). `None` = nothing to decide (empty, or only folders).
pub fn decide(folder: &Path, downloads: &Path) -> Option<Look> {
    if same(folder, downloads) { return Some(Look::Downloads); }
    let rd = std::fs::read_dir(folder).ok()?;
    let (mut files, mut visual, mut audio) = (0usize, 0usize, 0usize);
    for e in rd.flatten().take(3000) {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_file() { continue; }
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name == "desktop.ini" || name == "thumbs.db" { continue; }
        files += 1;
        let ext = name.rsplit_once('.').map(|(_, x)| x).unwrap_or("");
        match kind_of(ext) { Kind::Image | Kind::Video => visual += 1, Kind::Audio => audio += 1, _ => {} }
    }
    if files == 0 { return None; }
    // a single photo among documents does not make a photo folder
    if files >= 3 && visual * 10 >= files * 6 { return Some(Look::Pictures); }
    if files >= 3 && audio * 10 >= files * 6 { return Some(Look::Music); }
    Some(Look::Documents)
}

fn same(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn looks() {
        let base = std::env::temp_dir().join(format!("sw_views_{}", std::process::id()));
        let mk = |d: &str, names: &[&str]| { let p = base.join(d); std::fs::create_dir_all(&p).unwrap(); for n in names { std::fs::write(p.join(n), b"x").unwrap(); } p };
        let dl = mk("Downloads", &["a.pdf"]);
        assert_eq!(decide(&dl, &dl), Some(Look::Downloads));
        assert_eq!(decide(&mk("pics", &["1.jpg", "2.png", "3.mp4", "notes.txt", "desktop.ini"]), &dl), Some(Look::Pictures));
        assert_eq!(decide(&mk("music", &["a.mp3", "b.flac", "c.m4a", "cover.jpg"]), &dl), Some(Look::Music));
        assert_eq!(decide(&mk("docs", &["a.pdf", "b.docx", "x.jpg"]), &dl), Some(Look::Documents));
        assert_eq!(decide(&mk("two", &["1.jpg", "2.jpg"]), &dl), Some(Look::Documents), "too few to call it a photo folder");
        std::fs::create_dir_all(base.join("onlydirs").join("sub")).unwrap();
        assert_eq!(decide(&base.join("onlydirs"), &dl), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
