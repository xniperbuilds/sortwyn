//! Builds a real folder tree in %TEMP% and checks walk, search language, paths and snapshots.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sortwyn_index::query::{Query, SearchOptions, SortBy};
use sortwyn_index::{snapshot, walk, Index};

struct Tree { root: PathBuf }
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::process::Command::new("cmd").args(["/C", "rmdir", &self.root.join("loop").to_string_lossy()]).status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn file(p: &Path, bytes: usize) { fs::write(p, vec![b'x'; bytes]).unwrap(); }

fn tree(tag: &str) -> Tree {
    let root = std::env::temp_dir().join(format!("sortwyn_test_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("Docs").join("2026")).unwrap();
    fs::create_dir_all(root.join("Photos")).unwrap();
    file(&root.join("Invoice_KE_Nov.pdf"), 10);
    file(&root.join("رسید بجلی.pdf"), 20); // Urdu: "electricity receipt"
    file(&root.join("📸 beach day.jpg"), 30);
    file(&root.join("Photos").join("IMG_1234.JPG"), 40);
    file(&root.join("my report final.txt"), 5);
    file(&root.join("empty.log"), 0);
    file(&root.join("big.bin"), 2 * 1024 * 1024);
    file(&root.join("Docs").join("2026").join("report.docx"), 50);
    let old = root.join("Docs").join("old_notes.txt");
    file(&old, 1);
    let f = fs::File::options().write(true).open(&old).unwrap();
    // 2020-01-15 UTC
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_579_046_400)).unwrap();
    drop(f);
    // a junction back to the root: must not be followed (would loop forever)
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", &root.join("loop").to_string_lossy(), &root.to_string_lossy()])
        .output().unwrap();
    assert!(st.status.success(), "mklink /J failed");
    Tree { root }
}

fn names(idx: &Index, q: &str) -> Vec<String> {
    let query = Query::parse(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    let (rows, total) = query.run(idx, &SearchOptions { limit: 10_000, ..Default::default() });
    assert_eq!(rows.len(), total);
    rows.iter().map(|r| idx.entry(*r).name.to_string()).collect()
}

#[test]
fn walk_and_search_language() {
    let t = tree("q");
    let (idx, st) = walk::index_folder(&t.root);
    // 3 folders + loop junction + 9 files
    assert_eq!(st.rows, 13, "rows");
    assert_eq!(st.skipped_reparse, 1, "junction not followed");
    assert_eq!(idx.len(), 13);

    assert_eq!(names(&idx, "رسید"), vec!["رسید بجلی.pdf"]);
    assert_eq!(names(&idx, "📸"), vec!["📸 beach day.jpg"]);
    assert_eq!(names(&idx, "invoice"), vec!["Invoice_KE_Nov.pdf"]);
    assert_eq!(names(&idx, "ext:pdf").len(), 2);
    assert_eq!(names(&idx, "ext:.PDF;jpg").len(), 4);
    let jpg = names(&idx, "*.jpg");
    assert_eq!(jpg.len(), 2, "{jpg:?}");
    assert_eq!(names(&idx, "size:>1mb"), vec!["big.bin"]);
    assert_eq!(names(&idx, "size:empty"), vec!["empty.log"]);
    assert_eq!(names(&idx, "size:10..20").len(), 2);
    assert_eq!(names(&idx, "dm:2020"), vec!["old_notes.txt"]);
    assert_eq!(names(&idx, "dm:2020-01-15"), vec!["old_notes.txt"]);
    assert!(names(&idx, "dm:today").contains(&"big.bin".to_string()));
    assert!(!names(&idx, "dm:today").contains(&"old_notes.txt".to_string()));
    assert_eq!(names(&idx, r"docs\2026"), vec!["2026", "report.docx"]);
    assert_eq!(names(&idx, "path:photos ext:jpg"), vec!["IMG_1234.JPG"]);
    let folders = names(&idx, "folder:");
    assert_eq!(folders.len(), 4, "{folders:?}"); // Docs, 2026, Photos, loop
    assert_eq!(names(&idx, "folder:doc"), vec!["Docs"]);
    assert!(!names(&idx, "file:").contains(&"Docs".to_string()));
    assert_eq!(names(&idx, "invoice | رسید").len(), 2);
    assert_eq!(names(&idx, "invoice|رسید").len(), 2);
    assert_eq!(names(&idx, "ext:pdf !invoice"), vec!["رسید بجلی.pdf"]);
    assert_eq!(names(&idx, "\"report final\""), vec!["my report final.txt"]);
    assert_eq!(names(&idx, r"regex:^img_\d+"), vec!["IMG_1234.JPG"]);
    assert!(names(&idx, "nothing_matches_this_xyz").is_empty());

    for bad in ["size:abc", "dm:nonsense", "regex:(", "ext:", "!", "drive:1"] {
        assert!(Query::parse(bad).is_err(), "{bad} should be an error");
    }
}

#[test]
fn paths_and_sorting() {
    let t = tree("p");
    let (idx, _) = walk::index_folder(&t.root);
    let q = Query::parse("report.docx").unwrap();
    let (rows, _) = q.run(&idx, &SearchOptions::default());
    assert_eq!(idx.path(rows[0]), t.root.join("Docs").join("2026").join("report.docx").to_string_lossy());
    assert_eq!(idx.folder(rows[0]), t.root.join("Docs").join("2026").to_string_lossy());

    let (by_size, _) = Query::parse("file:").unwrap().run(&idx, &SearchOptions { sort: SortBy::Size, descending: true, ..Default::default() });
    assert_eq!(idx.entry(by_size[0]).name, "big.bin");
    let (limited, total) = Query::parse("file:").unwrap().run(&idx, &SearchOptions { limit: 3, ..Default::default() });
    assert_eq!(limited.len(), 3);
    assert_eq!(total, 9);
}

#[test]
fn snapshot_roundtrip_and_corruption() {
    let t = tree("s");
    let (idx, _) = walk::index_folder(&t.root);
    let snap = t.root.join("index.swix");
    snapshot::save(&idx, &snap).unwrap();
    let back = snapshot::load(&snap).unwrap();
    assert_eq!(back.len(), idx.len());
    assert_eq!(back.volumes(), idx.volumes());
    for q in ["رسید", "ext:pdf", "size:>1mb", r"docs\2026", "dm:2020"] {
        assert_eq!(names(&back, q), names(&idx, q), "{q}");
    }
    // truncated file must be rejected, not half-loaded
    let bytes = fs::read(&snap).unwrap();
    fs::write(&snap, &bytes[..bytes.len() / 2]).unwrap();
    assert!(snapshot::load(&snap).is_err());
    // flipped magic
    let mut b2 = bytes.clone();
    b2[0] = b'X';
    fs::write(&snap, &b2).unwrap();
    assert!(snapshot::load(&snap).is_err());
    // a bad parent row inside an otherwise well-formed file
    let mut b3 = bytes.clone();
    // columns at the end: parent u32, size u64, mtime i64, flags u8, vol u8, key u64, then "END!"
    let n = idx.len();
    let tail = b3.len() - 4 - (8 + n * 8) - (8 + n) * 2 - (8 + n * 8) * 2 - (8 + n * 4);
    // first parent value sits right after the parent column's length prefix
    let first_parent = tail + 8;
    b3[first_parent..first_parent + 4].copy_from_slice(&(idx.len() as u32 + 7).to_le_bytes());
    fs::write(&snap, &b3).unwrap();
    assert!(snapshot::load(&snap).is_err(), "out-of-range parent accepted");
}

#[test]
fn merge_two_volumes() {
    let a = tree("ma");
    let b = tree("mb");
    let (mut ia, _) = walk::index_folder(&a.root);
    let (ib, _) = walk::index_folder(&b.root);
    let n = ia.len() + ib.len();
    ia.merge(ib);
    assert_eq!(ia.len(), n);
    assert_eq!(names(&ia, "رسید").len(), 2);
    let (rows, _) = Query::parse("report.docx").unwrap().run(&ia, &SearchOptions::default());
    let paths: Vec<String> = rows.iter().map(|r| ia.path(*r)).collect();
    assert!(paths.iter().any(|p| p.starts_with(&*a.root.to_string_lossy())));
    assert!(paths.iter().any(|p| p.starts_with(&*b.root.to_string_lossy())));
}
