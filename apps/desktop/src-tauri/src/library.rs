//! Libraries (plan §18.2): every HTML page (and PDFs, videos … ) on the PC on one page, from the
//! search index. Favourites and in-app folders ("collections") are virtual: files stay where
//! they are. Store: %LOCALAPPDATA%\Sortwyn\library.json.
// lazy: favourites/collections remember the path; a file moved outside Sortwyn drops out of them.
// Upgrade: key by NTFS file id from the service index so links survive moves (plan §18.2).
// lazy: no live thumbnails yet (cards show the page title); upgrade = WebView2 offscreen capture.
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Collection { pub name: String, pub items: Vec<String> }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Store { pub favs: Vec<String>, pub collections: Vec<Collection> }

fn store_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("library.json")
}
static STORE: std::sync::LazyLock<Mutex<Store>> = std::sync::LazyLock::new(|| {
    Mutex::new(std::fs::read(store_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default())
});
fn save(s: &Store) {
    let p = store_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

/// page title cache: path -> (mtime, title)
static TITLES: std::sync::LazyLock<Mutex<HashMap<String, (i64, String)>>> = std::sync::LazyLock::new(Default::default);

fn html_title(path: &str) -> String {
    let mut buf = vec![0u8; 16 * 1024];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    let s = String::from_utf8_lossy(&buf[..n]);
    let l = s.to_lowercase();
    let Some(a) = l.find("<title") else { return String::new() };
    let Some(b) = l[a..].find('>').map(|i| a + i + 1) else { return String::new() };
    let Some(c) = l[b..].find("</title").map(|i| b + i) else { return String::new() };
    let t = s.get(b..c).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    t.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").chars().take(120).collect()
}

/// Places whose pages are not the user's own (help files, caches, packages, installers).
fn noise(p: &str) -> bool {
    let l = p.to_lowercase();
    const BAD: [&str; 16] = [r"\appdata\", r"\node_modules\", r"\program files", r"\programdata\", r"\windows\", r"\$recycle.bin\", r"\site-packages\",
        r"\.git\", r"\cache\", r"\caches\", r"\temp\", r"\vendor\", r"\target\", r"\dist\", r"\.venv\", r"\bower_components\"];
    BAD.iter().any(|b| l.contains(b)) || l.contains(r"\docs\api\") || l.contains(r"\help\")
}

const KINDS: [(&str, &str); 8] = [
    ("html", "ext:html;htm;xhtml;mhtml"), ("pdf", "ext:pdf"), ("video", "ext:mp4;mkv;mov;avi;webm;wmv;m4v"), ("music", "ext:mp3;flac;m4a;wav;ogg;opus;aac"),
    ("fonts", "ext:ttf;otf;woff;woff2"), ("apps", "ext:exe;msi;msix;appx"), ("scripts", "ext:py;ps1;bat;cmd;sh;js"), ("office", "ext:doc;docx;xls;xlsx;ppt;pptx;csv"),
];

#[derive(Serialize)]
pub struct Card { pub path: String, pub name: String, pub title: String, pub size: u64, pub mtime: i64, pub fav: bool, pub cols: Vec<String> }

#[derive(Serialize)]
pub struct LibOut { pub cards: Vec<Card>, pub hidden_noise: usize, pub mode: &'static str, pub collections: Vec<(String, usize)>, pub favs: usize }

#[tauri::command]
pub async fn library(state: tauri::State<'_, AppState>, kind: String, all: bool) -> Result<LibOut, String> {
    let q = KINDS.iter().find(|(k, _)| *k == kind).map(|(_, q)| *q).ok_or("unknown library")?.to_string();
    let local = state.local.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let out = crate::search::run(&local, q, 20_000, "date", true);
        let st = STORE.lock().unwrap().clone();
        let favs: std::collections::HashSet<String> = st.favs.iter().map(|p| p.to_lowercase()).collect();
        let mut hidden = 0;
        let mut cards = vec![];
        let mut titles = TITLES.lock().unwrap();
        for it in out.items.into_iter().filter(|i| !i.dir) {
            if !all && noise(&it.path) && !favs.contains(&it.path.to_lowercase()) { hidden += 1; continue; }
            let title = if kind == "html" {
                match titles.get(&it.path) {
                    Some((m, t)) if *m == it.mtime => t.clone(),
                    _ => { let t = html_title(&it.path); titles.insert(it.path.clone(), (it.mtime, t.clone())); t }
                }
            } else { String::new() };
            let pl = it.path.to_lowercase();
            cards.push(Card {
                fav: favs.contains(&pl),
                cols: st.collections.iter().filter(|c| c.items.iter().any(|x| x.to_lowercase() == pl)).map(|c| c.name.clone()).collect(),
                path: it.path, name: it.name, title, size: it.size, mtime: it.mtime,
            });
        }
        // favourites first, then newest
        cards.sort_by(|a, b| b.fav.cmp(&a.fav).then(b.mtime.cmp(&a.mtime)));
        Ok(LibOut { cards, hidden_noise: hidden, mode: out.mode, collections: st.collections.iter().map(|c| (c.name.clone(), c.items.len())).collect(), favs: st.favs.len() })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn lib_fav(path: String, on: bool) -> usize {
    let mut s = STORE.lock().unwrap();
    s.favs.retain(|p| !p.eq_ignore_ascii_case(&path));
    if on && std::path::Path::new(&path).is_file() { s.favs.push(path); }
    save(&s);
    s.favs.len()
}

fn clean_name(n: &str) -> Result<String, String> {
    let n = n.trim();
    if n.is_empty() || n.len() > 60 { return Err("A folder name needs 1–60 characters.".into()); }
    Ok(n.to_string())
}

#[tauri::command]
pub fn lib_collection(action: String, name: String, new_name: Option<String>, path: Option<String>) -> Result<Vec<(String, usize)>, String> {
    let mut s = STORE.lock().unwrap();
    let name = clean_name(&name)?;
    let idx = s.collections.iter().position(|c| c.name.eq_ignore_ascii_case(&name));
    match action.as_str() {
        "create" => { if idx.is_some() { return Err("A folder with that name already exists.".into()); } s.collections.push(Collection { name, items: vec![] }); }
        "rename" => {
            let nn = clean_name(new_name.as_deref().unwrap_or(""))?;
            let i = idx.ok_or("No such folder.")?;
            if s.collections.iter().enumerate().any(|(j, c)| j != i && c.name.eq_ignore_ascii_case(&nn)) { return Err("A folder with that name already exists.".into()); }
            s.collections[i].name = nn;
        }
        "delete" => { let i = idx.ok_or("No such folder.")?; s.collections.remove(i); } // files themselves untouched
        "add" | "remove" => {
            let p = path.ok_or("No file given.")?;
            let i = match idx { Some(i) => i, None if action == "add" => { s.collections.push(Collection { name, items: vec![] }); s.collections.len() - 1 } None => return Err("No such folder.".into()) };
            s.collections[i].items.retain(|x| !x.eq_ignore_ascii_case(&p));
            if action == "add" {
                if !std::path::Path::new(&p).is_file() { return Err("That file no longer exists.".into()); }
                s.collections[i].items.push(p);
            }
        }
        _ => return Err("unknown action".into()),
    }
    save(&s);
    Ok(s.collections.iter().map(|c| (c.name.clone(), c.items.len())).collect())
}
