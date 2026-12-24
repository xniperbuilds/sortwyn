//! `sortwyn selftest-live C: <test folder on C:> <log file>` — elevated end-to-end check of live
//! updates on a real volume. Creates, renames, moves, grows and deletes files ONLY inside its own
//! new sub-folder of <test folder>, and removes that sub-folder at the end.
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use sortwyn_index::query::{Query, SearchOptions};
use sortwyn_index::usn::{catch_up, CatchUp, Journal};
use sortwyn_index::{ntfs, snapshot, Index};

fn hits(idx: &Index, q: &str) -> Vec<(String, u64)> {
    let (rows, _) = Query::parse(q).unwrap().run(idx, &SearchOptions::default());
    rows.iter().map(|r| (idx.path(*r), idx.entry(*r).size)).collect()
}

pub fn run(letter: char, base: &Path, log: &Path) -> bool {
    let mut out = String::new();
    let mut pass = true;
    macro_rules! say { ($($t:tt)*) => {{ let l = format!($($t)*); println!("{l}"); writeln!(out, "{l}").ok(); }} }
    macro_rules! check {
        ($ok:expr, $what:expr) => {{
            let ok = $ok;
            if !ok { pass = false; }
            say!("{} {}", if ok { "PASS" } else { "FAIL" }, $what);
        }};
    }

    let dir = base.join(format!("sw_live_{}", std::process::id()));
    let t = Instant::now();
    let mut idx = match ntfs::index_volume(letter) {
        Ok(i) => i,
        Err(e) => { say!("FAIL index: {e}"); let _ = fs::write(log, out); return false; }
    };
    let v = &idx.volumes()[0];
    say!("indexed {} rows in {:.1}s · journal {:x} from usn {} · label '{}' serial {:08X} fs {}",
        idx.len(), t.elapsed().as_secs_f64(), v.usn_journal_id, v.next_usn, v.label, v.serial, v.fs);
    check!(v.usn_journal_id != 0, "journal position recorded at index time");
    let mut j = match Journal::open(letter, 0) {
        Ok(j) => j,
        Err(e) => { say!("FAIL journal: {e}"); let _ = fs::write(log, out); return false; }
    };
    let step = |idx: &mut Index, j: &mut Journal, label: &str| {
        let t = Instant::now();
        let r = catch_up(idx, j);
        let ms = t.elapsed().as_millis();
        (r, ms, label.to_string())
    };

    let (r, ms, _) = step(&mut idx, &mut j, "replay scan window");
    say!("replay of changes made during the scan: {r:?} in {ms} ms");
    check!(matches!(r, Ok(CatchUp::Applied(_))), "replay after scan");

    // 1. create
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("alpha_live.txt"), b"0123456789").unwrap();
    fs::write(dir.join("زندہ فائل.txt"), b"urdu").unwrap();
    let (r, ms, _) = step(&mut idx, &mut j, "create");
    say!("create: {r:?} in {ms} ms");
    let a = hits(&idx, "alpha_live.txt");
    check!(a.len() == 1 && a[0].0 == dir.join("alpha_live.txt").to_string_lossy() && a[0].1 == 10, format!("new file found with path + size 10: {a:?}"));
    check!(hits(&idx, "زندہ").len() == 1, "new Urdu-named file found");

    // 2. rename + move + grow
    fs::rename(dir.join("alpha_live.txt"), dir.join("sub").join("beta_live.txt")).unwrap();
    fs::write(dir.join("sub").join("beta_live.txt"), [b'x'; 30]).unwrap();
    let (r, ms, _) = step(&mut idx, &mut j, "rename");
    say!("rename+move+grow: {r:?} in {ms} ms");
    let b = hits(&idx, "beta_live.txt");
    check!(hits(&idx, "alpha_live").is_empty(), "old name gone");
    check!(b.len() == 1 && b[0].0 == dir.join("sub").join("beta_live.txt").to_string_lossy() && b[0].1 == 30, format!("renamed+moved+grown: {b:?}"));

    // 3. rename the folder: every path under it changes
    fs::rename(dir.join("sub"), dir.join("sub_renamed")).unwrap();
    let (r, ms, _) = step(&mut idx, &mut j, "folder rename");
    say!("folder rename: {r:?} in {ms} ms");
    let b = hits(&idx, "beta_live.txt");
    check!(b.len() == 1 && b[0].0 == dir.join("sub_renamed").join("beta_live.txt").to_string_lossy(), format!("child path follows folder rename: {b:?}"));

    // 4. snapshot, change while "off", reload, catch up
    let snap = base.join("selftest.swix");
    idx.compact();
    snapshot::save(&idx, &snap).unwrap();
    fs::write(dir.join("gamma_while_off.txt"), b"g").unwrap();
    let mut back = snapshot::load(&snap).unwrap();
    let _ = fs::remove_file(&snap);
    let (r, ms, _) = step(&mut back, &mut j, "restart");
    say!("restart catch-up: {r:?} in {ms} ms");
    check!(hits(&back, "gamma_while_off").len() == 1, "change made while off is caught after reload");
    idx = back;

    // 5. delete everything we made
    fs::remove_dir_all(&dir).unwrap();
    let (r, ms, _) = step(&mut idx, &mut j, "delete");
    say!("delete: {r:?} in {ms} ms");
    check!(hits(&idx, "beta_live").is_empty() && hits(&idx, "زندہ").is_empty() && hits(&idx, "gamma_while_off").is_empty(), "deleted files gone");
    check!(hits(&idx, &format!("folder:sw_live_{}", std::process::id())).is_empty(), "deleted folder gone");

    say!("{}", if pass { "ALL PASS" } else { "SOME FAILED" });
    let _ = fs::write(log, out);
    pass
}
