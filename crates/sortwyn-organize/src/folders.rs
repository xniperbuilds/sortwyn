//! Whole folders as one unit (plan §16.1): a photo album, a show season, a movie with subtitles,
//! a music album, a portable app, a course. Never split, never automatic, project folders untouched.
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::classify::{classify, kind_of, Decision, Kind};
use crate::protect;

pub enum FolderVerdict { Move(Decision), Keep(String), Ignore }

/// Folder names Sortwyn itself makes when it organizes a folder in place: never treat them as albums.
const OWN: &[&str] = &[
    "pictures", "documents", "videos", "music", "archives", "software", "spreadsheets", "presentations", "books", "fonts",
    "design", "torrents", "invoices", "screenshots", "whatsapp", "camera", "shows", "movies", "cv", "finance", "personal",
    "study", "installers", "albums", "sortwyn",
];

struct Tally { files: usize, kinds: std::collections::HashMap<Kind, usize>, newest: SystemTime, oldest_y: i32, sample_video: Option<String>, biggest_video: (u64, String), exe: usize, dll: usize }

fn tally(dir: &Path) -> Tally {
    let mut t = Tally { files: 0, kinds: Default::default(), newest: SystemTime::UNIX_EPOCH, oldest_y: 9999, sample_video: None, biggest_video: (0, String::new()), exe: 0, dll: 0 };
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.file_attributes() & 0x10 != 0 {
                if depth < 3 && md.file_attributes() & 0x400 == 0 { stack.push((e.path(), depth + 1)); }
                continue;
            }
            t.files += 1;
            if t.files > 5000 { return t; }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let ext = name.rsplit('.').next().unwrap_or("").to_string();
            let k = kind_of(&ext);
            *t.kinds.entry(k).or_default() += 1;
            if ext == "exe" { t.exe += 1; }
            if ext == "dll" { t.dll += 1; }
            if let Ok(m) = md.modified() {
                if m > t.newest { t.newest = m; }
                let y = 1970 + (m.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs() / 31_556_952) as i32;
                t.oldest_y = t.oldest_y.min(y);
            }
            if k == Kind::Video {
                if t.sample_video.is_none() { t.sample_video = Some(e.file_name().to_string_lossy().into()); }
                if md.file_size() > t.biggest_video.0 { t.biggest_video = (md.file_size(), e.file_name().to_string_lossy().into()); }
            }
        }
    }
    t
}

fn share(t: &Tally, k: Kind) -> f32 { *t.kinds.get(&k).unwrap_or(&0) as f32 / t.files.max(1) as f32 }

pub fn classify_folder(dir: &Path, inside: bool, now: SystemTime) -> FolderVerdict {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if inside && OWN.contains(&name.to_lowercase().as_str()) { return FolderVerdict::Ignore; }
    if protect::system_place(&dir.join("x")) { return FolderVerdict::Ignore; }
    let Ok(md) = std::fs::symlink_metadata(dir) else { return FolderVerdict::Ignore };
    if md.file_attributes() & (0x2 | 0x4 | 0x400) != 0 { return FolderVerdict::Ignore; } // hidden / system / link
    if let Some(m) = protect::project_marker(dir, Some(dir)) {
        return FolderVerdict::Keep(format!("Folder is a project or app (found {m}) — kept as it is"));
    }
    let t = tally(dir);
    if t.files == 0 { return FolderVerdict::Ignore; }
    if t.files > 5000 { return FolderVerdict::Keep("Very large folder — move it yourself if you want to".into()); }
    if now.duration_since(t.newest).unwrap_or_default() < Duration::from_secs(10 * 60) {
        return FolderVerdict::Keep("Something inside changed in the last 10 minutes".into());
    }
    let d = |folder: String, reason: &str, confidence: f32| FolderVerdict::Move(Decision { folder, reason: reason.into(), confidence, rule: "folder" });

    // a season / show: videos named S01E02
    if share(&t, Kind::Video) >= 0.5 {
        if let Some(v) = &t.sample_video {
            if let Some(dec) = classify(v, (2000, 1)).filter(|x| x.rule == "episode") {
                // Videos\Shows\The Office\Season 3 -> keep the folder under the show
                let show = dec.folder.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or(dec.folder);
                return d(show, "Folder of TV episodes", 0.8);
            }
        }
        // a movie: one main video (+ subtitles / extras)
        if *t.kinds.get(&Kind::Video).unwrap_or(&0) <= 3 {
            let film = classify(&t.biggest_video.1, (2000, 1)).filter(|x| x.rule == "movie");
            if film.is_some() || name.chars().any(|c| c.is_ascii_digit()) {
                return d("Videos\\Movies".into(), "Movie folder", 0.75);
            }
        }
        return d("Videos".into(), "Folder of videos", 0.7);
    }
    if share(&t, Kind::Image) >= 0.8 {
        let y = if t.oldest_y < 9999 { t.oldest_y } else { 2000 };
        return d(format!("Pictures\\Albums\\{y}"), "Photo album", 0.75);
    }
    if share(&t, Kind::Audio) >= 0.7 { return d("Music".into(), "Music album", 0.75); }
    if t.exe >= 1 && t.dll >= 2 { return d("Software".into(), "Portable app (program files inside)", 0.7); }
    let lname = name.to_lowercase();
    if (share(&t, Kind::Document) + share(&t, Kind::Slides) + share(&t, Kind::Sheet)) >= 0.6
        && (["semester", "assignment", "lecture", "course", "notes", "syllabus"].iter().any(|w| lname.contains(w))
            || regex::Regex::new(r"(?i)\b[a-z]{2,4}\s?\d{3}\b").map(|r| r.is_match(&name)).unwrap_or(false)) {
        return d("Documents\\Study".into(), "Course / study folder", 0.75);
    }
    FolderVerdict::Ignore // mixed folders are left as they are
}
