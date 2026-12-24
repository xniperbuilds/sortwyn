//! Live updates for walked volumes (USB / FAT / exFAT): folder reconcile + change watcher.
use std::fs;

use sortwyn_index::query::{Query, SearchOptions};
use sortwyn_index::{walk, Index};

fn find(idx: &Index, q: &str) -> Vec<String> {
    let (rows, _) = Query::parse(q).unwrap().run(idx, &SearchOptions::default());
    rows.iter().map(|r| idx.path(*r)).collect()
}

#[test]
fn reconcile_create_rename_delete_and_new_subtree() {
    let root = std::env::temp_dir().join(format!("sortwyn_walk_live_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("Music")).unwrap();
    fs::write(root.join("a.txt"), b"1").unwrap();
    fs::write(root.join("Music").join("song.mp3"), b"12").unwrap();
    let (mut idx, _) = walk::index_folder(&root);
    let r = |p: &str| root.join(p).to_string_lossy().into_owned();
    assert_eq!(find(&idx, "song"), vec![r("Music\\song.mp3")]);

    // new file in root, renamed file, grown file
    fs::write(root.join("نیا.txt"), b"new").unwrap();
    fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
    fs::write(root.join("Music").join("song.mp3"), vec![0u8; 5000]).unwrap();
    assert!(walk::reconcile(&mut idx, 0, "") > 0);
    assert!(walk::reconcile(&mut idx, 0, "Music") > 0);
    assert_eq!(find(&idx, "نیا"), vec![r("نیا.txt")]);
    assert!(find(&idx, "a.txt").is_empty());
    assert_eq!(find(&idx, "b.txt"), vec![r("b.txt")]);
    assert_eq!(find(&idx, "size:>4kb"), vec![r("Music\\song.mp3")]);

    // a whole new folder tree appears (reconciling its path adds it via the parent)
    fs::create_dir_all(root.join("Photos").join("2026")).unwrap();
    fs::write(root.join("Photos").join("2026").join("IMG_1.jpg"), b"j").unwrap();
    walk::reconcile(&mut idx, 0, "Photos\\2026");
    assert_eq!(find(&idx, "img_1"), vec![r("Photos\\2026\\IMG_1.jpg")]);

    // a folder disappears with everything in it
    fs::remove_dir_all(root.join("Music")).unwrap();
    walk::reconcile(&mut idx, 0, "");
    assert!(find(&idx, "song").is_empty());
    assert!(find(&idx, "folder:music").is_empty());

    // nothing changed -> nothing applied
    assert_eq!(walk::reconcile(&mut idx, 0, ""), 0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn watcher_reports_the_changed_folder() {
    let root = std::env::temp_dir().join(format!("sortwyn_watch_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("Docs")).unwrap();
    let w = walk::FolderWatcher::new(&root).unwrap();
    let r2 = root.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(r2.join("Docs").join("x.txt"), b"x").unwrap();
    });
    let folders = w.wait().unwrap();
    writer.join().unwrap();
    assert!(folders.iter().any(|f| f == "Docs" || f.is_empty()), "{folders:?}");
    drop(w);
    let _ = fs::remove_dir_all(&root);
}
