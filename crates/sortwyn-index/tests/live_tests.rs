//! Live changes on an in-memory index (no admin needed): the same `Change`s the USN reader emits.
use sortwyn_index::query::{Query, SearchOptions};
use sortwyn_index::{snapshot, Change, Index, IndexBuilder, VolumeInfo, FLAG_DIR};

const SEQ1: u64 = 1 << 48;
const SEQ2: u64 = 2 << 48;
fn k(rec: u64) -> u64 { SEQ1 | rec }

fn base() -> Index {
    let vol = VolumeInfo { root: "C:\\".into(), serial: 1, label: "T".into(), fs: "NTFS".into(), usn_journal_id: 9, next_usn: 100 };
    let mut b = IndexBuilder::new(vol);
    let root = SEQ1 | 5; // NTFS root record, never a row
    b.push(k(10), root, "Users", 0, 0, FLAG_DIR);
    b.push(k(11), k(10), "alex", 0, 0, FLAG_DIR);
    b.push(k(12), k(11), "Downloads", 0, 0, FLAG_DIR);
    b.push(k(13), k(12), "report.pdf", 100, 1, 0);
    b.push(k(14), k(11), "Documents", 0, 0, FLAG_DIR);
    b.finish()
}

fn find(idx: &Index, q: &str) -> Vec<String> {
    let (rows, _) = Query::parse(q).unwrap().run(idx, &SearchOptions::default());
    rows.iter().map(|r| idx.path(*r)).collect()
}

#[test]
fn create_rename_move_delete() {
    let mut idx = base();
    assert_eq!(find(&idx, "report"), vec![r"C:\Users\alex\Downloads\report.pdf"]);

    // create a new file in Downloads
    assert!(idx.apply(&Change::Upsert { vol: 0, key: k(20), parent_key: k(12), name: "رسید.pdf".into(), flags: 0 }));
    assert_eq!(find(&idx, "رسید"), vec![r"C:\Users\alex\Downloads\رسید.pdf"]);
    // its size arrives later
    assert!(idx.apply(&Change::Meta { vol: 0, key: k(20), size: 2048, mtime: 5, flags: 0 }));
    assert_eq!(find(&idx, "size:2kb").len(), 1);

    // rename report.pdf -> Invoice_Nov.pdf
    assert!(idx.apply(&Change::Upsert { vol: 0, key: k(13), parent_key: k(12), name: "Invoice_Nov.pdf".into(), flags: 0 }));
    assert!(find(&idx, "report").is_empty());
    assert_eq!(find(&idx, "invoice"), vec![r"C:\Users\alex\Downloads\Invoice_Nov.pdf"]);

    // move it to Documents
    assert!(idx.apply(&Change::Upsert { vol: 0, key: k(13), parent_key: k(14), name: "Invoice_Nov.pdf".into(), flags: 0 }));
    assert_eq!(find(&idx, "invoice"), vec![r"C:\Users\alex\Documents\Invoice_Nov.pdf"]);

    // renaming a folder renames every path under it
    assert!(idx.apply(&Change::Upsert { vol: 0, key: k(14), parent_key: k(11), name: "Docs".into(), flags: FLAG_DIR }));
    assert_eq!(find(&idx, "invoice"), vec![r"C:\Users\alex\Docs\Invoice_Nov.pdf"]);

    // the same change twice is a no-op (journal records repeat)
    assert!(!idx.apply(&Change::Upsert { vol: 0, key: k(14), parent_key: k(11), name: "Docs".into(), flags: FLAG_DIR }));

    // delete
    assert!(idx.apply(&Change::Delete { vol: 0, key: k(20) }));
    assert!(find(&idx, "رسید").is_empty());
    assert!(!idx.apply(&Change::Delete { vol: 0, key: k(20) }), "second delete is a no-op");
    assert_eq!(idx.live_len(), 5);
    assert!(idx.garbage_ratio() > 0.0);
}

#[test]
fn reused_record_number_is_a_new_file() {
    let mut idx = base();
    // record 13 deleted and reused for another file with sequence 2, without a delete record seen
    idx.apply(&Change::Upsert { vol: 0, key: SEQ2 | 13, parent_key: k(12), name: "new.txt".into(), flags: 0 });
    assert!(find(&idx, "report").is_empty(), "old file in a reused record must disappear");
    assert_eq!(find(&idx, "new.txt"), vec![r"C:\Users\alex\Downloads\new.txt"]);
    // a change addressed to the old sequence must not touch the new file
    assert!(!idx.apply(&Change::Delete { vol: 0, key: k(13) }));
    assert_eq!(find(&idx, "new.txt").len(), 1);
}

#[test]
fn unknown_parent_goes_top_level_and_changes_for_unknown_rows_are_ignored() {
    let mut idx = base();
    idx.apply(&Change::Upsert { vol: 0, key: k(30), parent_key: k(999), name: "orphan.txt".into(), flags: 0 });
    assert_eq!(find(&idx, "orphan"), vec![r"C:\orphan.txt"]);
    assert!(!idx.apply(&Change::Meta { vol: 0, key: k(777), size: 1, mtime: 1, flags: 0 }));
    assert!(!idx.apply(&Change::Delete { vol: 0, key: k(777) }));
}

#[test]
fn compact_keeps_results_and_frees_garbage() {
    let mut idx = base();
    for i in 0..50u64 {
        idx.apply(&Change::Upsert { vol: 0, key: k(100 + i), parent_key: k(12), name: format!("tmp_{i}.txt"), flags: 0 });
    }
    for i in 0..50u64 { idx.apply(&Change::Delete { vol: 0, key: k(100 + i) }); }
    idx.apply(&Change::Upsert { vol: 0, key: k(13), parent_key: k(14), name: "kept.pdf".into(), flags: 0 });
    let before = find(&idx, "pdf");
    idx.compact();
    assert_eq!(idx.len(), idx.live_len(), "no tombstones after compact");
    assert_eq!(idx.garbage_ratio(), 0.0);
    assert_eq!(find(&idx, "pdf"), before);
    // still live-updatable after compaction (lookup rebuilt from keys)
    assert!(idx.apply(&Change::Upsert { vol: 0, key: k(13), parent_key: k(12), name: "kept.pdf".into(), flags: 0 }));
    assert_eq!(find(&idx, "kept"), vec![r"C:\Users\alex\Downloads\kept.pdf"]);

    // and survives a snapshot round trip, keys included
    let p = std::env::temp_dir().join(format!("sortwyn_live_{}.swix", std::process::id()));
    snapshot::save(&idx, &p).unwrap();
    let mut back = snapshot::load(&p).unwrap();
    let _ = std::fs::remove_file(&p);
    assert!(back.apply(&Change::Delete { vol: 0, key: k(13) }));
    assert!(find(&back, "kept").is_empty());
}
