//! End-to-end organizer tests on generated dummy files in _TestLab (never real user files).
use std::collections::HashMap;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sortwyn_organize::journal::Journal;
use sortwyn_organize::{mover, plan};

fn lab(tag: &str) -> PathBuf {
    // not under %TEMP% (never organized) and not inside this repository (a project: kept whole)
    let base = std::env::var_os("SORTWYN_TEST_LAB").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").expect("USERPROFILE")).join("SortwynTestLab"));
    let base = base.join("Sortwyn");
    fs::create_dir_all(&base).unwrap();
    let d = base.join(format!("{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn old_file(p: &Path, bytes: &[u8]) {
    fs::write(p, bytes).unwrap();
    let f = fs::File::options().write(true).open(p).unwrap();
    // both times: Auto waits on the newer of "modified" and "arrived here" (created)
    use std::os::windows::fs::FileTimesExt;
    let old = SystemTime::now() - Duration::from_secs(3 * 86_400);
    f.set_times(fs::FileTimes::new().set_modified(old).set_created(old)).unwrap();
}

#[test]
fn scan_apply_undo_on_a_messy_downloads_folder() {
    let base = lab("e2e");
    let dl = base.join("Downloads");
    let root = base.join("Sortwyn");
    fs::create_dir_all(&dl).unwrap();
    let files: &[(&str, &[u8])] = &[
        ("Screenshot 2026-07-19 163620.png", b"png-1"),
        ("IMG-20261214-WA0012.jpg", b"wa"),
        ("Invoice_KE_Nov.pdf", b"%PDF-invoice"),
        ("Alex CV 2026.docx", b"cv"),
        ("The.Big.Show.S02E05.1080p.mkv", b"ep"),
        ("Inception (2010) 720p.mkv", b"movie"),
        ("VSCodeUserSetup-x64-1.96.exe", b"MZ"),
        ("رسید بجلی.pdf", b"%PDF-urdu"),
        ("holiday.jpg", b"jpg"),
        ("mystery.xyz", b"?"),
        ("main.rs", b"fn main(){}"),
        ("big.zip.crdownload", b"partial"),
        ("locked_report.pdf", b"%PDF-locked"),
    ];
    let mut before: HashMap<String, u64> = HashMap::new();
    for (n, b) in files {
        let p = dl.join(n);
        old_file(&p, b);
        before.insert(n.to_string(), mover::hash_file(&p).unwrap());
    }
    // a file still being written (fresh), a hidden file, a shortcut
    fs::write(dl.join("just_saved.pdf"), b"new").unwrap();
    old_file(&dl.join("secret.txt"), b"h");
    std::process::Command::new("attrib").args(["+h", &dl.join("secret.txt").to_string_lossy()]).status().unwrap();
    old_file(&dl.join("App.lnk"), b"lnk");

    // ---------- scan ----------
    let p = plan::scan(&dl, &root, SystemTime::now());
    let by_name: HashMap<&str, &plan::Suggestion> = p.suggestions.iter().map(|s| (s.name.as_str(), s)).collect();
    let folder = |n: &str| by_name.get(n).map(|s| s.folder.clone()).unwrap_or_else(|| "-".into());
    assert_eq!(folder("Screenshot 2026-07-19 163620.png"), r"Pictures\Screenshots\2026-07");
    assert_eq!(folder("IMG-20261214-WA0012.jpg"), r"Pictures\WhatsApp\2026");
    assert_eq!(folder("Invoice_KE_Nov.pdf").split('\\').take(2).collect::<Vec<_>>(), vec!["Documents", "Invoices"]);
    assert_eq!(folder("Alex CV 2026.docx"), r"Documents\CV");
    assert_eq!(folder("The.Big.Show.S02E05.1080p.mkv"), r"Videos\Shows\The Big Show\Season 2");
    assert_eq!(folder("Inception (2010) 720p.mkv"), r"Videos\Movies\Inception (2010)");
    assert_eq!(folder("VSCodeUserSetup-x64-1.96.exe"), r"Software\Installers");
    assert_eq!(folder("رسید بجلی.pdf"), "Documents", "Urdu name: type only");
    assert!(!by_name["holiday.jpg"].auto, "type-only suggestion must not be automatic");
    assert!(by_name["Screenshot 2026-07-19 163620.png"].auto);
    // loose code / unknown types: a by-type suggestion only, never automatic
    assert_eq!(folder("main.rs"), "Code");
    assert_eq!(folder("mystery.xyz"), r"Other\XYZ");
    assert!(!by_name["main.rs"].auto && !by_name["mystery.xyz"].auto);
    assert_eq!(p.left_alone, 0);
    let why = |n: &str| p.skipped.iter().find(|s| s.name == n).map(|s| s.why.clone()).unwrap_or_default();
    assert!(why("big.zip.crdownload").contains("downloading"));
    assert!(why("just_saved.pdf").contains("10 minutes"));
    assert!(why("secret.txt").contains("Hidden"));
    assert!(why("App.lnk").contains("Shortcut"));

    // ---------- a name already taken at the destination ----------
    let inv_dir = PathBuf::from(&by_name["Invoice_KE_Nov.pdf"].dst_dir);
    fs::create_dir_all(&inv_dir).unwrap();
    fs::write(inv_dir.join("Invoice_KE_Nov.pdf"), b"someone else's file").unwrap();

    // ---------- apply while one file is open in another program ----------
    let j = Journal::open(&base.join("journal.db")).unwrap();
    let locked = fs::File::options().read(true).share_mode(0).open(dl.join("locked_report.pdf")).unwrap();
    let rep = plan::apply(&j, &root, &p.suggestions, "suggest").unwrap();
    drop(locked);
    assert_eq!(rep.moved, p.suggestions.len() - 1, "{:?}", rep.failed);
    assert_eq!(rep.failed.len(), 1);
    assert!(rep.failed[0].1.contains("open in another program"));
    assert!(dl.join("locked_report.pdf").exists(), "locked file stays");
    assert_eq!(fs::read(inv_dir.join("Invoice_KE_Nov.pdf")).unwrap(), b"someone else's file", "never overwrite");
    assert_eq!(mover::hash_file(&inv_dir.join("Invoice_KE_Nov (2).pdf")).unwrap(), before["Invoice_KE_Nov.pdf"]);
    for s in &p.suggestions {
        if s.name == "locked_report.pdf" { continue; }
        assert!(!Path::new(&s.src).exists(), "{} should have moved", s.name);
    }
    assert!(!j.find_moved("Inception", 5).unwrap().is_empty(), "where did it go? search works");

    // ---------- undo the whole batch ----------
    let u = j.undo_batch(rep.batch).unwrap();
    assert_eq!(u.restored, rep.moved, "{:?}", u.messages);
    for (n, h) in &before {
        if n == "big.zip.crdownload" || n == "mystery.xyz" || n == "main.rs" { continue; }
        assert_eq!(mover::hash_file(&dl.join(n)).unwrap(), *h, "{n} back, byte for byte");
    }
    assert!(!root.join("Pictures").exists(), "folders Sortwyn made are tidied away");
    assert!(inv_dir.join("Invoice_KE_Nov.pdf").exists(), "the other file is untouched");
    let b = &j.batches(5).unwrap()[0];
    assert_eq!((b.moved, b.undone, b.failed), (0, rep.moved as i64, 1));
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn long_paths_and_read_only_files_move() {
    // casegrid case 50 (22-Dec): a 260+ character path looked like "another drive" (\\?\C:\ vs C:\),
    // took the copy path, and the read-only original could not be removed
    let base = lab("longro");
    let name = format!("notes_{}.xyz", "x".repeat(200));
    let long = base.join(&name);
    let lp = |p: &Path| PathBuf::from(format!(r"\\?\{}", p.display()));
    fs::write(lp(&long), b"long").unwrap();
    assert!(mover::same_volume(&long, &base), "a long path is on the same drive as its folder");
    // read-only, moved across "drives" (forced copy path): original removed, copy kept intact
    let ro = base.join("readonly.pdf");
    fs::write(&ro, b"ro-content").unwrap();
    let mut perm = fs::metadata(&ro).unwrap().permissions(); perm.set_readonly(true); fs::set_permissions(&ro, perm).unwrap();
    let out = base.join("out");
    let m = mover::move_into(&ro, &out, "readonly.pdf", true).unwrap();
    assert!(m.copied_across_drives && !ro.exists() && fs::read(&m.dst).unwrap() == b"ro-content");
    // and the long, read-only one on the same drive
    let mut perm = fs::metadata(lp(&long)).unwrap().permissions(); perm.set_readonly(true); fs::set_permissions(lp(&long), perm).unwrap();
    let m2 = mover::move_into(&long, &out, &name, false).unwrap();
    assert!(!m2.copied_across_drives, "same drive: a rename, not a copy");
    for p in [m.dst.clone(), m2.dst.clone()] { let mut q = fs::metadata(lp(&p)).unwrap().permissions(); q.set_readonly(false); let _ = fs::set_permissions(lp(&p), q); }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cross_drive_path_copies_verifies_and_removes() {
    let base = lab("xdrive");
    let src = base.join("a.bin");
    fs::write(&src, vec![7u8; 3 * 1024 * 1024 + 17]).unwrap();
    let h = mover::hash_file(&src).unwrap();
    let m = mover::move_into(&src, &base.join("dest"), "a.bin", true).unwrap();
    assert!(m.copied_across_drives && !src.exists());
    assert_eq!(mover::hash_file(&m.dst).unwrap(), h);
    assert_eq!(m.hash, Some(h));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn crash_recovery_settles_pending_moves() {
    let base = lab("crash");
    let j = Journal::open(&base.join("j.db")).unwrap();
    let b = j.new_batch("test", &base.join("Sortwyn")).unwrap();
    // 1: moved, then the app died before writing "done"
    let (s1, d1) = (base.join("one.txt"), base.join("Sortwyn").join("one.txt"));
    fs::write(&s1, b"1").unwrap();
    let id1 = j.begin(b, &s1, &d1, 1, "t").unwrap();
    fs::create_dir_all(d1.parent().unwrap()).unwrap();
    fs::rename(&s1, &d1).unwrap();
    // 2: died before moving
    let (s2, d2) = (base.join("two.txt"), base.join("Sortwyn").join("two.txt"));
    fs::write(&s2, b"2").unwrap();
    let id2 = j.begin(b, &s2, &d2, 1, "t").unwrap();
    // 3: cross-drive copy finished, original not yet removed
    let (s3, d3) = (base.join("three.txt"), base.join("Sortwyn").join("three.txt"));
    fs::write(&s3, b"3").unwrap();
    fs::write(&d3, b"3").unwrap();
    let id3 = j.begin(b, &s3, &d3, 1, "t").unwrap();

    assert_eq!(j.recover().unwrap(), 3);
    assert_eq!(j.action(id1).unwrap().unwrap().status, "done");
    assert_eq!(j.action(id2).unwrap().unwrap().status, "failed");
    assert_eq!(j.action(id3).unwrap().unwrap().status, "failed");
    assert!(s3.exists() && !d3.exists(), "exactly one copy left: the original");
    // and a recovered "done" move can still be undone
    assert_eq!(j.undo_action(id1).unwrap().restored, 1);
    assert!(s1.exists());
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn inside_mode_sorts_a_folder_into_its_own_subfolders_and_leaves_them_alone_next_time() {
    let base = lab("inside");
    let dl = base.join("Downloads");
    fs::create_dir_all(&dl).unwrap();
    old_file(&dl.join("Screenshot 2026-12-01 101010.png"), b"s");
    old_file(&dl.join("Invoice_NORTHWIND.pdf"), b"i");
    old_file(&dl.join("holiday.jpg"), b"h");
    let p = plan::scan(&dl, &dl, SystemTime::now());
    let f: HashMap<&str, &str> = p.suggestions.iter().map(|s| (s.name.as_str(), s.folder.as_str())).collect();
    assert_eq!(f["Screenshot 2026-12-01 101010.png"], r"Screenshots\2026-12");
    assert!(f["Invoice_NORTHWIND.pdf"].starts_with(r"Invoices\"));
    assert_eq!(f["holiday.jpg"], "Pictures");
    let j = Journal::open(&base.join("j.db")).unwrap();
    let r = plan::apply(&j, &dl, &p.suggestions, "suggest").unwrap();
    assert_eq!(r.moved, 3);
    assert!(dl.join("Screenshots").join("2026-12").join("Screenshot 2026-12-01 101010.png").exists());
    // second scan: the new sub-folders are not touched, nothing left to do
    assert!(plan::scan(&dl, &dl, SystemTime::now()).suggestions.is_empty());
    assert!(plan::scan(&dl.join("Screenshots"), &dl, SystemTime::now()).suggestions.is_empty(), "sorted output is never re-sorted");
    // undo tidies the sub-folders it made but never removes Downloads itself
    assert_eq!(j.undo_batch(r.batch).unwrap().restored, 3);
    assert!(dl.is_dir() && !dl.join("Screenshots").exists() && dl.join("holiday.jpg").exists());
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn auto_moves_only_sure_settled_files_and_respects_undo() {
    use sortwyn_organize::auto;
    let base = lab("auto");
    let dl = base.join("Downloads");
    fs::create_dir_all(&dl).unwrap();
    old_file(&dl.join("Screenshot 2026-12-01 101010.png"), b"s"); // sure
    old_file(&dl.join("IMG-20261210-WA0004.jpg"), b"w");           // sure
    old_file(&dl.join("holiday.jpg"), b"h");                        // type only -> not auto
    fs::write(dl.join("Screenshot 2026-12-22 120000.png"), b"new").unwrap(); // sure but just saved
    let j = Journal::open(&base.join("j.db")).unwrap();
    let list = auto::folders(&[dl.to_string_lossy().into()], "same");
    let opts = auto::AutoOptions::default();

    let r = auto::pass(&j, &list, SystemTime::now(), &opts);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].1.moved, 2, "only the two sure, settled files");
    assert!(dl.join("holiday.jpg").exists(), "type-only files wait for the user");
    assert!(dl.join("Screenshot 2026-12-22 120000.png").exists(), "fresh file waits 10 minutes");
    assert_eq!(j.batches(1).unwrap()[0].mode, "auto");

    // the user undoes one move -> Auto never takes that file again
    let wa = j.actions(r[0].1.batch).unwrap().into_iter().find(|a| a.src.ends_with("WA0004.jpg")).unwrap();
    assert_eq!(j.undo_action(wa.id).unwrap().restored, 1);
    assert!(dl.join("IMG-20261210-WA0004.jpg").exists());
    assert!(auto::pass(&j, &list, SystemTime::now(), &opts).is_empty(), "undone file stays put");
    assert!(dl.join("IMG-20261210-WA0004.jpg").exists());
    // …until the user clears that choice
    j.forget_kept(&dl.join("IMG-20261210-WA0004.jpg")).unwrap();
    assert_eq!(auto::pass(&j, &list, SystemTime::now(), &opts)[0].1.moved, 1);
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn tidy_inside_only_mixed_folders_and_never_apps_albums_or_own() {
    use sortwyn_organize::deep;
    let base = lab("deep");
    let desk = base.join("Desktop");
    let mk = |rel: &str| { let p = desk.join(rel); fs::create_dir_all(p.parent().unwrap()).unwrap(); old_file(&p, rel.as_bytes()); };
    // mixed: should be tidied inside itself
    mk("Old laptop stuff/Invoice_KE_Jan.pdf");
    mk("Old laptop stuff/Screenshot 2026-03-04 101010.png");
    mk("Old laptop stuff/IMG-20260101-WA0001.jpg");
    mk("Old laptop stuff/notes.xyz");
    // a deeper mixed folder (level 2)
    mk("Work/2025 docs/bill_ptcl_dec.pdf");
    mk("Work/2025 docs/Screenshot 2026-01-02 101010.png");
    mk("Work/2025 docs/Alex CV 2026.docx");
    // a website: never split
    mk("my site/index.html");
    mk("my site/logo.png");
    mk("my site/Invoice_template.pdf");
    // one kind only: left as it is
    mk("Scans/Invoice_1.pdf");
    mk("Scans/Invoice_2.pdf");
    mk("Scans/Invoice_3.pdf");
    // an album: whole
    for i in 0..6 { mk(&format!("Trip photos/IMG_{i:04}.jpg")); }
    // Sortwyn's own output: never re-sorted
    mk("Invoices/2026/Invoice_x.pdf");
    mk("Invoices/2026/Screenshot 2026-05-05 101010.png");
    mk("Invoices/stray.mp3");

    let p = deep::plan_inside(&desk, &[], SystemTime::now());
    let by: HashMap<&str, &str> = p.suggestions.iter().map(|s| (s.name.as_str(), s.dst_dir.as_str())).collect();
    let old = desk.join("Old laptop stuff");
    assert_eq!(by["Invoice_KE_Jan.pdf"], old.join("Invoices").join("2026").to_str().unwrap(), "{:?}", p.suggestions);
    assert!(by["Screenshot 2026-03-04 101010.png"].starts_with(old.to_str().unwrap()));
    assert!(by.contains_key("bill_ptcl_dec.pdf"), "two levels down");
    assert!(!by.contains_key("logo.png") && !by.contains_key("Invoice_template.pdf"), "website kept whole");
    assert!(p.skipped.iter().any(|s| s.name == "my site"));
    assert!(!by.contains_key("Invoice_1.pdf"), "one kind only: not mixed");
    assert!(!by.keys().any(|k| k.starts_with("IMG_0")), "album kept whole");
    assert!(!by.contains_key("Invoice_x.pdf") && !by.contains_key("stray.mp3"), "own folders untouched");
    assert!(by["notes.xyz"].starts_with(old.join("Other").to_str().unwrap()), "unknown type: Other, inside its own folder");

    // apply as one batch rooted at the watched folder; undo puts all back
    let j = Journal::open(&base.join("j.db")).unwrap();
    let r = sortwyn_organize::plan::apply(&j, &desk, &p.suggestions, "tidy-inside").unwrap();
    assert_eq!(r.moved, p.suggestions.len(), "{:?}", r.failed);
    assert!(old.join("Invoices").join("2026").join("Invoice_KE_Jan.pdf").exists());
    assert!(deep::plan_inside(&desk, &[], SystemTime::now()).suggestions.is_empty(), "second look: nothing left to do");
    assert_eq!(j.undo_batch(r.batch).unwrap().restored, p.suggestions.len());
    assert!(old.join("Invoice_KE_Jan.pdf").exists() && !old.join("Invoices").exists());
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn auto_into_a_sortwyn_folder_inside_each_with_wait_and_everything() {
    use sortwyn_organize::auto;
    let base = lab("auto_inside");
    let dl = base.join("Downloads");
    let desk = base.join("Desktop");
    fs::create_dir_all(&dl).unwrap();
    fs::create_dir_all(&desk).unwrap();
    old_file(&dl.join("Invoice_KE_Jan.pdf"), b"i");                 // sure
    old_file(&dl.join("holiday.jpg"), b"h");                        // type only
    old_file(&dl.join("notes.xyz"), b"x");                          // no place
    old_file(&desk.join("Screenshot 2026-12-01 101010.png"), b"s"); // sure
    old_file(&desk.join("App.lnk"), b"l");                          // shortcut: never
    fs::create_dir_all(dl.join("My stuff")).unwrap();               // user folder: never
    let j = Journal::open(&base.join("j.db")).unwrap();
    let list = auto::folders(&[dl.to_string_lossy().into(), desk.to_string_lossy().into()], "inside");
    assert_eq!(list[0].root, dl.join("Sortwyn"));

    // a 1-hour wait: the 3-day-old files qualify
    let opts = auto::AutoOptions { wait: Duration::from_secs(3600), everything: true, inside_folders: false, exclude: vec![] };
    let r = auto::pass(&j, &list, SystemTime::now(), &opts);
    assert_eq!(r.iter().map(|x| x.1.moved).sum::<usize>(), 4, "{r:?}"); // incl. notes.xyz -> Other (everything)

    assert!(!dl.join("holiday.jpg").exists(), "everything: type-only files move too");
    assert!(!dl.join("notes.xyz").exists() && desk.join("App.lnk").exists() && dl.join("My stuff").is_dir());
    assert!(dl.join("Sortwyn").join("Invoices").is_dir(), "short names in the Sortwyn folder: Sortwyn\\Invoices");
    // the Sortwyn folder itself is never taken apart on the next pass
    assert!(auto::pass(&j, &list, SystemTime::now(), &opts).is_empty());

    // a file that arrived just now waits, however old its own date is
    let fresh = dl.join("IMG-20250101-WA0001.jpg");
    fs::write(&fresh, b"new").unwrap();
    fs::File::options().write(true).open(&fresh).unwrap().set_modified(SystemTime::now() - Duration::from_secs(9 * 86_400)).unwrap();
    assert!(auto::pass(&j, &list, SystemTime::now(), &opts).is_empty(), "copied in a moment ago: waits");
    assert!(fresh.exists());
    // a 1-day wait keeps the 3-day-old ones moving but not a 2-hour-old one
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    assert!(auto::pass(&j, &list, later, &auto::AutoOptions { wait: Duration::from_secs(86_400), everything: true, inside_folders: false, exclude: vec![] }).is_empty());
    assert_eq!(auto::pass(&j, &list, later, &opts)[0].1.moved, 1, "after the 1-hour wait it goes");
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn folders_move_as_units_and_text_decides_unnamed_documents() {
    let base = lab("units");
    let dl = base.join("Downloads");
    // album, season, movie, project, mixed, and a folder Sortwyn made itself
    let album = dl.join("Murree Trip");
    fs::create_dir_all(&album).unwrap();
    for i in 0..6 { old_file(&album.join(format!("p{i}.jpg")), b"j"); }
    let season = dl.join("The Office S03");
    fs::create_dir_all(&season).unwrap();
    for e in 1..4 { old_file(&season.join(format!("The.Office.S03E0{e}.720p.mkv")), b"v"); }
    let movie = dl.join("Dune 2021");
    fs::create_dir_all(&movie).unwrap();
    old_file(&movie.join("Dune (2021) 1080p.mkv"), b"vvvvvvvv");
    old_file(&movie.join("Dune.srt"), b"s");
    let proj = dl.join("my-app");
    fs::create_dir_all(&proj).unwrap();
    old_file(&proj.join("package.json"), b"{}");
    old_file(&proj.join("a.jpg"), b"j");
    let mixed = dl.join("stuff");
    fs::create_dir_all(&mixed).unwrap();
    old_file(&mixed.join("a.txt"), b"t");
    old_file(&mixed.join("b.mp3"), b"m");
    old_file(&mixed.join("c.zip"), b"z");
    let own = dl.join("Pictures");
    fs::create_dir_all(&own).unwrap();
    for i in 0..3 { old_file(&own.join(format!("x{i}.png")), b"p"); }
    // an invoice with a meaningless name, known by its text
    old_file(&dl.join("1.pdf"), b"%PDF");

    let text = |p: &Path| -> Option<String> {
        p.file_name().filter(|n| *n == "1.pdf").map(|_| "NORTHWIND Tax Invoice No 9 Subtotal 100 VAT 15 Total 115".to_string())
    };
    let opt = plan::Options { text: Some(&text), folders: true, whole_drive: false, full_names: false };
    let p = plan::scan_with(&dl, &dl, SystemTime::now(), &opt);
    let f: HashMap<&str, (&str, bool, bool)> = p.suggestions.iter().map(|s| (s.name.as_str(), (s.folder.as_str(), s.is_folder, s.auto))).collect();
    assert!(f["Murree Trip"].0.starts_with("Albums\\"), "{:?}", f["Murree Trip"]);
    assert_eq!(f["The Office S03"].0, r"Shows\The Office");
    assert_eq!(f["Dune 2021"].0, "Movies");
    assert!(f.values().all(|(_, _, auto)| !auto) || f["1.pdf"].2 == false, "folders and text guesses never automatic");
    assert!(!f.contains_key("my-app"), "project folder never suggested");
    assert!(p.skipped.iter().any(|s| s.name == "my-app" && s.why.contains("project")));
    assert!(!f.contains_key("stuff"), "mixed folder left alone");
    assert!(!f.contains_key("Pictures"), "Sortwyn's own folders are never treated as albums");
    assert!(f["1.pdf"].0.starts_with("Invoices\\"), "text made 1.pdf an invoice: {:?}", f["1.pdf"]);
    assert!(f["Murree Trip"].1 && !f["1.pdf"].1);

    // apply the folder moves and undo them
    let j = Journal::open(&base.join("j.db")).unwrap();
    let items: Vec<_> = p.suggestions.iter().filter(|s| s.is_folder).cloned().collect();
    let r = plan::apply(&j, &dl, &items, "suggest").unwrap();
    assert_eq!(r.moved, 3, "{:?}", r.failed);
    assert!(dl.join("Shows").join("The Office").join("The Office S03").join("The.Office.S03E01.720p.mkv").exists(), "folder moved whole");
    assert!(dl.join("Movies").join("Dune 2021").join("Dune.srt").exists(), "subtitles stay with the movie");
    assert_eq!(j.undo_batch(r.batch).unwrap().restored, 3);
    assert!(season.join("The.Office.S03E03.720p.mkv").exists() && album.join("p5.jpg").exists());
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn duplicates_are_exact_and_recycled_only_after_a_fresh_check() {
    use sortwyn_organize::dupes;
    let base = lab("dupes");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut other = data.clone();
    other[150_000] ^= 1; // same size, same first 64 KB, different after
    let mk = |rel: &str, b: &[u8]| { let p = base.join(rel); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(&p, b).unwrap(); p };
    let orig = mk(r"Documents\report.bin", &data);
    let copy = mk(r"Downloads\sortwyn-test-dupe - Copy.bin", &data);
    let third = mk(r"Documents\old\report (1).bin", &data);
    mk(r"Documents\near.bin", &other);
    mk(r"Documents\tiny1.txt", b"same");
    mk(r"Documents\tiny2.txt", b"same");

    let r = dupes::find(&[base.clone()], 1024);
    assert_eq!(r.groups.len(), 1, "{:?}", r.groups);
    let g = &r.groups[0];
    assert_eq!(g.files.len(), 3, "near-copy and tiny files are not in the group");
    let kept: Vec<&str> = g.files.iter().filter(|f| f.keep).map(|f| f.path.as_str()).collect();
    assert_eq!(kept, vec![orig.to_str().unwrap()], "keep the one not in Downloads / not named copy");
    assert_eq!(r.wasted, 2 * 200_000);

    // the kept copy changed after the scan -> nothing is recycled
    fs::write(&orig, &other).unwrap();
    let rep = dupes::recycle(&[(third.to_string_lossy().into(), orig.to_string_lossy().into())]);
    assert_eq!(rep.recycled, 0);
    assert!(third.exists());
    fs::write(&orig, &data).unwrap();
    // kept copy missing -> refused
    let rep = dupes::recycle(&[(copy.to_string_lossy().into(), base.join("gone.bin").to_string_lossy().into())]);
    assert_eq!(rep.recycled, 0);
    // real one -> Recycle Bin (not deleted for good)
    let rep = dupes::recycle(&[(copy.to_string_lossy().into(), orig.to_string_lossy().into())]);
    assert_eq!(rep.recycled, 1, "{:?}", rep.refused);
    assert!(!copy.exists() && orig.exists() && third.exists());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn drive_like_my_pc_into_the_drive_root() {
    use sortwyn_organize::{drive, layout};
    let base = lab("likepc");
    // the "PC": invoices kept in Documents\Bills\<year>, screenshots in Pictures\Shots
    let pc = base.join("PC");
    let usb = base.join("USB");
    let mk = |p: PathBuf| { fs::create_dir_all(p.parent().unwrap()).unwrap(); old_file(&p, p.to_string_lossy().as_bytes()); };
    let year = {
        let l = layout::learn(&[], SystemTime::now());
        let _ = l; // (year of "now" in the same calendar maths as the classifier: take it from a file)
        let probe = base.join("probe.pdf"); mk(probe.clone());
        let d = sortwyn_organize::classify::classify("Invoice_probe.pdf", (2026, 1)).unwrap(); let _ = d;
        let t = fs::metadata(&probe).unwrap().modified().unwrap();
        let secs = t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as f64;
        (1970.0 + secs / 31_556_952.0).floor() as i32
    };
    for i in 0..4 { mk(pc.join("Documents").join("Bills").join(year.to_string()).join(format!("Invoice_{i}.pdf"))); }
    for i in 0..3 { mk(pc.join("Pictures").join("Shots").join(format!("Screenshot 2026-03-0{} 101010.png", i + 1))); }
    let l = layout::learn(&[("Documents".into(), pc.join("Documents")), ("Pictures".into(), pc.join("Pictures"))], SystemTime::now());
    assert!(l.rules.iter().any(|r| r.target == "Documents\\Bills\\{y}"), "{:?}", l.rules);

    // the messy drive
    mk(usb.join("stuff").join("Invoice_KE_Jan.pdf"));
    mk(usb.join("Screenshot 2026-03-04 101010.png"));
    mk(usb.join("Alex CV 2026.docx"));
    mk(usb.join("Documents").join("old notes.pdf")); // the drive's own library folder: left as it is
    let dp = drive::plan_drive_with(&usb, &usb, SystemTime::now(), Some(&l));
    let by: HashMap<&str, &str> = dp.plan.suggestions.iter().map(|s| (s.name.as_str(), s.dst_dir.as_str())).collect();
    assert_eq!(by["Invoice_KE_Jan.pdf"], usb.join("Documents").join("Bills").join(year.to_string()).to_str().unwrap(), "{:?}", dp.plan.suggestions);
    assert_eq!(by["Screenshot 2026-03-04 101010.png"], usb.join("Pictures").join("Shots").to_str().unwrap());
    assert!(by["Alex CV 2026.docx"].starts_with(usb.join("Documents").to_str().unwrap()), "no rule learned: Sortwyn's own place, at the root");
    assert!(!by.contains_key("old notes.pdf"), "drive's own Documents is already sorted");

    let items = dp.plan.suggestions.clone();
    let r = drive::apply(&usb, &usb, &items).unwrap();
    assert_eq!(r.moved, items.len(), "{:?}", r.failed);
    assert!(usb.join("Pictures").join("Shots").join("Screenshot 2026-03-04 101010.png").exists());
    let j = drive::open_journal(&usb).unwrap();
    let b = j.batches(1).unwrap()[0].clone();
    assert_eq!(j.undo_batch(b.id).unwrap().restored, items.len());
    assert!(usb.join("stuff").join("Invoice_KE_Jan.pdf").exists() && usb.join("Documents").join("old notes.pdf").exists());
    drop(j);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn drive_clean_up_whole_tree_with_its_own_journal() {
    use sortwyn_organize::drive;
    let base = lab("drive");
    let usb = base.join("USB");
    let mk = |rel: &str, b: &[u8]| { let p = usb.join(rel); fs::create_dir_all(p.parent().unwrap()).unwrap(); old_file(&p, b); };
    mk("Screenshot 2026-01-02 101010.png", b"1");
    mk("New folder/IMG-20260101-WA0001.jpg", b"2");
    mk("New folder/old stuff/Invoice_KE_Jan.pdf", b"3");
    mk("New folder/old stuff/notes.xyz", b"4");
    for i in 0..5 { mk(&format!("Wedding Pics/w{i}.jpg"), b"w"); }
    mk("Friends.S01E01.mkv", b"e");
    mk("code/package.json", b"{}");
    mk("code/logo.png", b"l");
    fs::create_dir_all(usb.join("Empty before")).unwrap();
    let dest = usb.join("Sortwyn");

    let dp = drive::plan_drive(&usb, &dest, SystemTime::now());
    let f: HashMap<&str, (&str, bool)> = dp.plan.suggestions.iter().map(|s| (s.name.as_str(), (s.folder.as_str(), s.is_folder))).collect();
    assert_eq!(f["Screenshot 2026-01-02 101010.png"].0, r"Pictures\Screenshots\2026-01");
    assert_eq!(f["IMG-20260101-WA0001.jpg"].0, r"Pictures\WhatsApp\2026", "files deep inside messy folders are found");
    assert!(f["Invoice_KE_Jan.pdf"].0.starts_with(r"Documents\Invoices"));
    assert!(f["Wedding Pics"].1, "album moves as one folder");
    assert!(!f.contains_key("w0.jpg"), "files inside a unit are not moved one by one");
    assert!(!f.contains_key("logo.png") && dp.plan.skipped.iter().any(|s| s.name == "code"), "project left as is");
    assert!(dp.after.iter().any(|(d, _)| d == r"Pictures\Screenshots\2026-01"));

    assert_eq!(f["notes.xyz"].0, r"Other\XYZ", "unknown type: offered for Other");
    // the user unticks the unknown file: it stays, and so does its folder
    let items: Vec<_> = dp.plan.suggestions.iter().filter(|s| !s.folder.starts_with("Other")).cloned().collect();
    let r = drive::apply(&usb, &dest, &items).unwrap();
    assert_eq!(r.moved, items.len(), "{:?}", r.failed);
    let moved_from: Vec<PathBuf> = items.iter().map(|s| PathBuf::from(&s.src)).collect();
    drive::tidy_emptied(&usb, &moved_from);
    assert!(!usb.join("New folder").join("old stuff").join("Invoice_KE_Jan.pdf").exists());
    assert!(usb.join("New folder").join("old stuff").join("notes.xyz").exists(), "unknown file stays, so its folder stays");
    assert!(usb.join("Empty before").is_dir(), "folders that were already empty are not touched");
    assert!(drive::journal_path(&usb).exists(), "history lives on the drive");

    // another PC: open the drive's journal and undo from it
    let j2 = drive::open_journal(&usb).unwrap();
    let b = j2.batches(1).unwrap()[0].clone();
    assert_eq!(b.mode, "drive-clean-up");
    assert_eq!(j2.undo_batch(b.id).unwrap().restored, items.len());
    assert!(usb.join("New folder").join("IMG-20260101-WA0001.jpg").exists() && usb.join("Wedding Pics").join("w4.jpg").exists());
    drop(j2);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn organize_root_is_never_organized_into_itself() {
    let base = lab("self");
    let root = base.join("Sortwyn");
    fs::create_dir_all(root.join("Pictures")).unwrap();
    old_file(&root.join("Pictures").join("Screenshot 1.png"), b"x");
    let p = plan::scan(&root.join("Pictures"), &root, SystemTime::now());
    assert!(p.suggestions.is_empty());
    let _ = fs::remove_dir_all(&base);
}
