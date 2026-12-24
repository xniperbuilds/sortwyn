//! User settings, stored as JSON in %APPDATA%\Sortwyn\settings.json.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// "dark" | "light" | "warm" | "system"
    pub theme: String,
    /// "compact" (28 px rows) | "dense" (22) | "comfortable" (36)
    pub density: String,
    /// Quick Search position: "top" | "center" | "mouse" | "bottom" | "last"
    pub quick_position: String,
    /// Where the user last dragged the Quick Search box (physical px), for "last".
    pub quick_last: Option<(i32, i32)>,
    /// Preferred hotkey; empty = pick the first free one.
    pub hotkey: String,
    /// Extra folders whose documents are read for "found inside" (the user's own folders are
    /// always included).
    pub content_roots: Vec<String>,
    /// Auto mode: Sortwyn moves the files it is sure about by itself (off by default).
    pub auto_enabled: bool,
    /// Folders Auto mode looks after (empty = Downloads).
    pub auto_folders: Vec<String>,
    /// "inside" = a Sortwyn folder inside each watched folder (Downloads\Sortwyn\Pictures),
    /// "same" = new folders right inside each watched folder, "sortwyn" = %USERPROFILE%\Sortwyn
    pub auto_into: String,
    /// Auto mode waits this long after a file arrives or changes (minutes; 10 is the floor).
    pub auto_wait_min: u32,
    /// false = only files Sortwyn is sure about; true = every file that has a place (type too).
    pub auto_everything: bool,
    /// Auto also sorts the files inside mixed folders, each within its own folder.
    pub auto_inside_folders: bool,
    /// Folders Sortwyn never touches (Auto, tidy-inside and Organize skip everything in them).
    pub auto_exclude: Vec<String>,
    /// Volume serial numbers of drives the user does not want to be asked about when plugged in.
    pub drive_never_ask: Vec<u32>,
    /// The first-run tour and the "organize automatically?" question have been shown.
    pub onboarded: bool,
    /// Set a fitting Explorer view the first time a folder opens (photos = large icons …).
    pub folder_views: bool,
    /// Explorer right-click: Organize / Search here / Find duplicates here.
    pub explorer_menu: bool,
    /// Start in the tray when Windows starts (Quick Search hotkey and Auto mode work from there).
    pub start_with_windows: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: "dark".into(), density: "compact".into(), quick_position: "top".into(), quick_last: None, hotkey: String::new(), content_roots: vec![],
            auto_enabled: false, auto_folders: vec![], auto_into: "same".into(), auto_wait_min: 10, auto_everything: false, auto_inside_folders: false, auto_exclude: vec![], drive_never_ask: vec![], onboarded: false, folder_views: true, explorer_menu: true, start_with_windows: true }
    }
}

fn path() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).unwrap_or_default().sanitized()
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }

    /// Unknown values (hand-edited file, older version) fall back to defaults instead of breaking.
    pub fn sanitized(mut self) -> Settings {
        let d = Settings::default();
        if !["dark", "light", "warm", "system"].contains(&self.theme.as_str()) { self.theme = d.theme; }
        if !["compact", "dense", "comfortable"].contains(&self.density.as_str()) { self.density = d.density; }
        if !["top", "center", "mouse", "bottom", "last"].contains(&self.quick_position.as_str()) { self.quick_position = d.quick_position; }
        if !["same", "inside", "sortwyn"].contains(&self.auto_into.as_str()) { self.auto_into = d.auto_into.clone(); }
        if ![10, 30, 60, 1440].contains(&self.auto_wait_min) { self.auto_wait_min = d.auto_wait_min; }
        // Auto folders: real folders, never system places, no duplicates
        let mut seen_auto = std::collections::HashSet::new();
        self.auto_folders.retain(|p| {
            let path = std::path::Path::new(p.trim());
            path.is_dir() && !sortwyn_organize::protect::system_place(&path.join("x")) && seen_auto.insert(p.trim().to_lowercase())
        });
        let mut seen_ex = std::collections::HashSet::new();
        self.auto_exclude.retain(|p| std::path::Path::new(p.trim()).is_dir() && seen_ex.insert(p.trim().to_lowercase()));
        // only real folders, no duplicates, not a whole drive root of Windows
        let mut seen = std::collections::HashSet::new();
        self.content_roots.retain(|p| {
            let p = p.trim();
            let ok = std::path::Path::new(p).is_dir() && !p.to_lowercase().starts_with(r"c:\windows");
            ok && seen.insert(p.to_lowercase().trim_end_matches('\\').to_string())
        });
        self
    }

    /// Folders Auto mode looks after (Downloads when none chosen).
    pub fn auto_watch(&self) -> Vec<String> {
        if self.auto_folders.is_empty() {
            let d = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default().join("Downloads");
            vec![d.to_string_lossy().into_owned()]
        } else { self.auto_folders.clone() }
    }

    /// Every folder read for "found inside": the user's own folders + the extra ones.
    pub fn all_content_roots(&self) -> Vec<std::path::PathBuf> {
        let mut v = crate::search::user_roots();
        for r in &self.content_roots {
            let p = std::path::PathBuf::from(r);
            if !v.iter().any(|x| p.starts_with(x)) { v.push(p); }
        }
        v
    }
}
