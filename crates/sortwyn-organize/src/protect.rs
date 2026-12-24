//! Files and folders Sortwyn must never move (plan §5.5 + audit A1/A2). Every check here answers
//! "why not" in words the user can read in the Suggestions list.
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_REPARSE: u32 = 0x400;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x4_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

/// A file younger than this may still be downloading or being saved.
pub const SETTLE: Duration = Duration::from_secs(10 * 60);

/// Files that mark a folder as a project / game / app: the whole folder stays as it is.
const PROJECT_MARKERS: &[&str] = &[
    ".git", ".svn", ".hg", "package.json", "cargo.toml", "pom.xml", "build.gradle", "go.mod", "pyproject.toml",
    "requirements.txt", ".venv", "venv", "node_modules", "composer.json", "gemfile", "makefile", "cmakelists.txt",
    "steamapps", "steam_api.dll", "steam_api64.dll", "unityplayer.dll", "desktop.ini",
];
const PROJECT_EXTS: &[&str] = &["sln", "csproj", "vcxproj", "uproject", "xcodeproj", "pbxproj"];
const PARTIAL_EXTS: &[&str] = &["crdownload", "part", "partial", "tmp", "download", "!ut", "opdownload", "aria2", "dtapart", "!qb"];
const NEVER_NAMES: &[&str] = &["desktop.ini", "thumbs.db", ".ds_store", "ntuser.dat"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    SystemPlace,
    InsideProject(String),
    StillDownloading,
    TooNew,
    HiddenOrSystem,
    CloudOnly,
    Shortcut,
    Link,
    Gone,
}

impl Skip {
    pub fn why(&self) -> String {
        match self {
            Skip::SystemPlace => "Windows / program folder — never touched".into(),
            Skip::InsideProject(m) => format!("Part of a project or app (found {m}) — kept together"),
            Skip::StillDownloading => "Still downloading".into(),
            Skip::TooNew => "Changed in the last 10 minutes — may still be in use".into(),
            Skip::HiddenOrSystem => "Hidden or system file".into(),
            Skip::CloudOnly => "Online-only cloud file — moving it would download it".into(),
            Skip::Shortcut => "Shortcut — left where you put it".into(),
            Skip::Link => "Link or junction".into(),
            Skip::Gone => "No longer exists".into(),
        }
    }
}

/// System / app locations, decided from the path alone.
pub fn system_place(path: &Path) -> bool {
    let p = path.to_string_lossy().to_lowercase().replace('/', "\\");
    let rest = p.get(3..).unwrap_or(""); // after "c:\"
    ["windows\\", "program files\\", "program files (x86)\\", "programdata\\", "$recycle.bin\\", "system volume information\\", "recovery\\", "boot\\"]
        .iter().any(|s| rest.starts_with(s))
        || p.contains("\\appdata\\")
}

/// Is `dir` (or a folder above it, up to `stop`) a project / game / app folder?
pub fn project_marker(dir: &Path, stop: Option<&Path>) -> Option<String> {
    let mut cur = Some(dir);
    let mut depth = 0;
    while let Some(d) = cur {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten().take(400) {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if PROJECT_MARKERS.contains(&n.as_str()) && n != "desktop.ini" { return Some(n); }
                if let Some(ext) = n.rsplit('.').next() {
                    if n.contains('.') && PROJECT_EXTS.contains(&ext) { return Some(n); }
                }
            }
        }
        if stop.is_some_and(|s| d == s) || depth > 12 { break; }
        cur = d.parent();
        depth += 1;
    }
    None
}

/// Every reason not to move this file right now (`None` = OK to move).
/// `folder_is_project`: result of `project_marker` for the file's folder (checked once per folder).
pub fn check_file(path: &Path, folder_is_project: Option<&str>, now: SystemTime) -> Option<Skip> {
    if system_place(path) { return Some(Skip::SystemPlace); }
    if let Some(m) = folder_is_project { return Some(Skip::InsideProject(m.to_string())); }
    let Ok(md) = std::fs::symlink_metadata(path) else { return Some(Skip::Gone) };
    let a = md.file_attributes();
    if a & ATTR_REPARSE != 0 { return Some(Skip::Link); }
    if a & (ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS) != 0 { return Some(Skip::CloudOnly); }
    if a & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 { return Some(Skip::HiddenOrSystem); }
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if NEVER_NAMES.contains(&name.as_str()) { return Some(Skip::HiddenOrSystem); }
    let ext = name.rsplit('.').next().unwrap_or("");
    if name.contains('.') && PARTIAL_EXTS.contains(&ext) { return Some(Skip::StillDownloading); }
    if name.contains('.') && (ext == "lnk" || ext == "url") { return Some(Skip::Shortcut); }
    // a finished download sitting next to its ".crdownload" twin is not finished
    if let Some(parent) = path.parent() {
        for p in PARTIAL_EXTS {
            if parent.join(format!("{name}.{p}")).exists() { return Some(Skip::StillDownloading); }
        }
    }
    let modified = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    if now.duration_since(modified).unwrap_or_default() < SETTLE { return Some(Skip::TooNew); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_places() {
        for p in [r"C:\Windows\notepad.exe", r"C:\Program Files\App\a.dll", r"C:\Program Files (x86)\x.exe", r"C:\ProgramData\x\y.txt", r"C:\Users\a\AppData\Local\x.log"] {
            assert!(system_place(Path::new(p)), "{p}");
        }
        for p in [r"C:\Users\a\Downloads\setup.exe", r"D:\Movies\a.mkv", r"C:\Users\a\Desktop\windows notes.txt"] {
            assert!(!system_place(Path::new(p)), "{p}");
        }
    }
}
