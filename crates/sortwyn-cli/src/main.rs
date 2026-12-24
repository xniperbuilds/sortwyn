//! `sortwyn` command line (dev + power users).
//!   sortwyn index C:            read the NTFS MFT (admin) and save a snapshot
//!   sortwyn index D:\Photos     walk a folder (any file system, no admin)
//!   sortwyn q "invoice ext:pdf" [--sort name|path|size|date] [--desc] [--limit N] [--json]
//! Snapshot: %LOCALAPPDATA%\Sortwyn\index.swix (override with --snap <file>).
mod selftest;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use sortwyn_index::query::{Query, SearchOptions, SortBy};
use sortwyn_index::{ntfs, snapshot, walk, Index};

fn snap_path(args: &[String]) -> PathBuf {
    if let Some(p) = opt(args, "--snap") { return PathBuf::from(p); }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Sortwyn").join("index.swix")
}

fn opt<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).map(|s| s.as_str())
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn human(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut f = n as f64;
    let mut i = 0;
    while f >= 1024.0 && i < u.len() - 1 {
        f /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{f:.1} {}", u[i]) }
}

fn serde_json_pretty(r: &sortwyn_proto::Reply) -> String { format!("{r:#?}") }

fn is_drive(t: &str) -> Option<char> {
    let t = t.trim_end_matches(['\\', '/']);
    let mut c = t.chars();
    match (c.next(), c.next(), c.next()) {
        (Some(l), Some(':'), None) if l.is_ascii_alphabetic() => Some(l),
        _ => None,
    }
}

fn cmd_index(args: &[String]) -> Result<(), String> {
    let target = args.get(2).ok_or("usage: sortwyn index <C: | folder>")?;
    let t = Instant::now();
    let idx: Index = if let Some(letter) = is_drive(target) {
        match ntfs::index_volume(letter) {
            Ok(i) => i,
            Err(ntfs::NtfsError::AccessDenied) => {
                eprintln!("MFT needs admin; falling back to a folder walk (slower).");
                walk::index_folder(std::path::Path::new(&format!("{letter}:\\"))).0
            }
            Err(e) => return Err(e.to_string()),
        }
    } else {
        let (i, st) = walk::index_folder(std::path::Path::new(target));
        eprintln!("walk: {} rows, {} unreadable folders, {} links not followed", st.rows, st.unreadable_dirs, st.skipped_reparse);
        i
    };
    let took = t.elapsed();
    let sp = snap_path(args);
    if let Some(d) = sp.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    let t2 = Instant::now();
    snapshot::save(&idx, &sp).map_err(|e| format!("saving snapshot: {e}"))?;
    println!(
        "indexed {} items in {:.1} s · index RAM ~{} · snapshot saved in {} ms -> {}",
        idx.len(), took.as_secs_f64(), human(idx.memory_bytes() as u64), t2.elapsed().as_millis(), sp.display()
    );
    Ok(())
}

fn cmd_query(args: &[String]) -> Result<(), String> {
    let q = args.get(2).ok_or("usage: sortwyn q \"<query>\"")?;
    let sp = snap_path(args);
    let t = Instant::now();
    let idx = snapshot::load(&sp).map_err(|e| format!("no usable index at {} ({e}); run `sortwyn index C:` first", sp.display()))?;
    let load_ms = t.elapsed().as_millis();
    let query = Query::parse(q).map_err(|e| e.0)?;
    let sort = match opt(args, "--sort").unwrap_or("name") {
        "path" => SortBy::Path,
        "size" => SortBy::Size,
        "date" => SortBy::Date,
        _ => SortBy::Name,
    };
    let limit = opt(args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(50);
    let o = SearchOptions { limit, sort, descending: args.iter().any(|a| a == "--desc"), include_hidden: true };
    let t = Instant::now();
    let (rows, total) = query.run(&idx, &o);
    let q_ms = t.elapsed().as_secs_f64() * 1000.0;
    if args.iter().any(|a| a == "--json") {
        let items: Vec<String> = rows.iter().map(|r| {
            let e = idx.entry(*r);
            format!("{{\"path\":{},\"size\":{},\"dir\":{},\"mtime\":{}}}", json_str(&idx.path(*r)), e.size, e.is_dir(), e.mtime)
        }).collect();
        println!("{{\"total\":{total},\"ms\":{q_ms:.2},\"items\":[{}]}}", items.join(","));
    } else {
        for r in &rows {
            let e = idx.entry(*r);
            let size = if e.is_dir() { "<folder>".to_string() } else { human(e.size) };
            println!("{:>10}  {}", size, idx.path(*r));
        }
        println!("-- {total} matches ({} shown) · search {q_ms:.1} ms · index load {load_ms} ms · {} items", rows.len(), idx.len());
    }
    Ok(())
}

/// Loads the snapshot (or indexes), catches up with the journal, then stays live and prints changes.
fn cmd_watch(args: &[String]) -> Result<(), String> {
    use sortwyn_index::usn::{catch_up, CatchUp, Journal};
    let target = args.get(2).ok_or("usage: sortwyn watch <C: | folder>")?;
    let Some(letter) = is_drive(target) else {
        // any file system (USB, FAT, exFAT): walk once, then follow change notifications
        let root = std::path::Path::new(target);
        let (mut idx, _) = walk::index_folder(root);
        let w = walk::FolderWatcher::new(root).map_err(|e| e.to_string())?;
        println!("watching {} ({} items)", root.display(), idx.live_len());
        loop {
            let folders = w.wait().map_err(|e| e.to_string())?;
            let n: usize = folders.iter().map(|f| walk::reconcile(&mut idx, 0, f)).sum();
            if n > 0 { println!("{n} changes applied · {} items", idx.live_len()); }
        }
    };
    let sp = snap_path(args);
    let mut idx = match snapshot::load(&sp) {
        Ok(i) if i.volumes().first().is_some_and(|v| v.root.starts_with(letter.to_ascii_uppercase())) => i,
        _ => { eprintln!("no snapshot for {letter}: — indexing…"); ntfs::index_volume(letter).map_err(|e| e.to_string())? }
    };
    let mut j = Journal::open(letter, 0).map_err(|e| e.to_string())?;
    loop {
        match catch_up(&mut idx, &mut j).map_err(|e| e.to_string())? {
            CatchUp::Applied(0) => {}
            CatchUp::Applied(n) => println!("{n} changes applied · {} items", idx.live_len()),
            CatchUp::Rescan(why) => {
                eprintln!("rescan: {why}");
                idx = ntfs::index_volume(letter).map_err(|e| e.to_string())?;
            }
        }
        if idx.garbage_ratio() > 0.2 { idx.compact(); }
        std::thread::sleep(Duration::from_millis(500)); // lazy: poll; service will block on the journal (BytesToWaitFor) instead
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let r = match args.get(1).map(|s| s.as_str()) {
        Some("index") => cmd_index(&args),
        Some("q") | Some("search") => cmd_query(&args),
        Some("watch") => cmd_watch(&args),
        // sortwyn organize <folder> [--into same|sortwyn] [--sure-only] [--apply]
        // without --apply it only prints the plan (dry run). Uses the app's journal: Timeline + Undo work.
        Some("organize") => (|| -> Result<(), String> {
            use sortwyn_organize::{journal::Journal, plan};
            let folder = PathBuf::from(args.get(2).cloned().unwrap_or_default());
            if !folder.is_dir() { return Err(format!("not a folder: {}", folder.display())); }
            // --into sortwyn = %USERPROFILE%\Sortwyn · --into <folder> = that folder · default: inside the folder
            let root = match opt(&args, "--into") { Some("sortwyn") => plan::default_root(), Some(p) => PathBuf::from(p), None => folder.clone() };
            // --journal <file>: a separate history (tests keep the real Timeline clean)
            let jpath = opt(&args, "--journal").map(PathBuf::from).unwrap_or_else(Journal::default_path);
            let opt = plan::Options { text: None, folders: args.iter().any(|a| a == "--folders"), whole_drive: false, full_names: false };
            let p = plan::scan_with(&folder, &root, std::time::SystemTime::now(), &opt);
            let sure_only = args.iter().any(|a| a == "--sure-only");
            let items: Vec<_> = p.suggestions.iter().filter(|s| !sure_only || s.auto).cloned().collect();
            let mut by: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
            for s in &items { by.entry(s.folder.as_str()).or_default().push(s.name.as_str()); }
            for (f, names) in &by {
                println!("{f}  ({})", names.len());
                for n in names.iter().take(4) { println!("    {n}"); }
                if names.len() > 4 { println!("    … {} more", names.len() - 4); }
            }
            println!("-- {} to move into {} · {} kept safe · {} left alone", items.len(), root.display(), p.skipped.len(), p.left_alone);
            let mut why: std::collections::BTreeMap<&str, usize> = Default::default();
            for k in &p.skipped { *why.entry(k.why.as_str()).or_default() += 1; }
            for (w, n) in why { println!("   kept safe: {n} × {w}"); }
            if args.iter().any(|a| a == "--apply") {
                let j = Journal::open(&jpath).map_err(|e| e.to_string());
                let r = j.and_then(|j| plan::apply(&j, &root, &items, "suggest").map_err(|e| e.to_string()));
                match r {
                    Ok(r) => {
                        println!("APPLIED batch {}: {} moved, {} not moved", r.batch, r.moved, r.failed.len());
                        for (n, e) in r.failed.iter().take(20) { println!("   not moved: {n} — {e}"); }
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            } else { println!("(dry run — nothing moved; add --apply)"); Ok(()) }
        })(),
        // sortwyn undo <batch> [--journal file]: puts a batch back
        Some("undo") => (|| -> Result<(), String> {
            use sortwyn_organize::journal::Journal;
            let id: i64 = args.get(2).and_then(|s| s.parse().ok()).ok_or("usage: sortwyn undo <batch> [--journal file]")?;
            let jpath = opt(&args, "--journal").map(PathBuf::from).unwrap_or_else(Journal::default_path);
            let j = Journal::open(&jpath).map_err(|e| e.to_string())?;
            let r = j.undo_batch(id).map_err(|e| e.to_string())?;
            println!("UNDONE batch {id}: {} restored, {} missing, {} failed", r.restored, r.missing, r.failed);
            Ok(())
        })(),
        // sortwyn dupes <folder>... [--min-kb N] [--recycle]: exact copies; --recycle sends the
        // extra copies to the Recycle Bin (each re-checked first)
        Some("dupes") => {
            let mut roots = vec![];
            let mut min_kb = 100u64;
            let mut go = false;
            let mut it = args[2..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--min-kb" => min_kb = it.next().and_then(|s| s.parse().ok()).unwrap_or(100),
                    "--recycle" => go = true,
                    p => roots.push(PathBuf::from(p)),
                }
            }
            let t = std::time::Instant::now();
            let r = sortwyn_organize::dupes::find(&roots, min_kb * 1024);
            println!("{} files looked at, {} read, {} sets of copies, {:.1} MB in extra copies, {} online-only skipped ({:.1}s)",
                r.files_seen, r.hashed, r.groups.len(), r.wasted as f64 / 1e6, r.skipped_cloud, t.elapsed().as_secs_f64());
            let mut pairs = vec![];
            for g in r.groups.iter().take(50) {
                println!("  {} × {} bytes", g.files.len(), g.size);
                let keep = g.files.iter().find(|f| f.keep).unwrap();
                for f in &g.files {
                    println!("    {} {}", if f.keep { "keep   " } else { "recycle" }, f.path);
                    if !f.keep { pairs.push((f.path.clone(), keep.path.clone())); }
                }
            }
            if go {
                let rep = sortwyn_organize::dupes::recycle(&pairs);
                println!("recycled {} ({:.1} MB), left alone {:?}", rep.recycled, rep.freed as f64 / 1e6, rep.refused);
            }
            Ok(())
        }
        // sortwyn similar <folder>...: look-alike photos (read only)
        Some("similar") => {
            let roots: Vec<PathBuf> = args[2..].iter().map(PathBuf::from).collect();
            let t = std::time::Instant::now();
            let r = sortwyn_content::similar::find(&roots, 1024);
            println!("{} photos looked at, {} unreadable, {} online-only skipped, {} sets ({:.1}s)", r.looked_at, r.unreadable, r.skipped_cloud, r.groups.len(), t.elapsed().as_secs_f64());
            for g in r.groups.iter().take(30) {
                println!("  set of {}", g.photos.len());
                for p in &g.photos { println!("    {} {}x{} {} B  {}", if p.keep { "keep" } else { "    " }, p.w, p.h, p.size, p.path); }
            }
            Ok(())
        }
        // sortwyn inside <folder> <word...>: index document text under folder, then search it
        Some("inside") => {
            let root = PathBuf::from(args.get(2).cloned().unwrap_or_default());
            let terms: Vec<String> = args[3..].to_vec();
            let mut ci = sortwyn_content::ContentIndex::default();
            let t = Instant::now();
            let st = ci.refresh(&[root], |_| {});
            println!("{st:?} in {:.1}s", t.elapsed().as_secs_f64());
            let hits = ci.search(&terms, 1000);
            println!("{} documents contain {:?}", hits.len(), terms);
            for h in hits {
                println!("{}\n    {}", ci.docs[h.doc as usize].path, h.snippet);
            }
            Ok(())
        }
        // ask the running service (no admin needed; results filtered to what this user may see)
        Some("svc-status") => sortwyn_proto::client::call(&sortwyn_proto::Request::Status)
            .map(|r| println!("{}", serde_json_pretty(&r))).map_err(|e| e.to_string()),
        Some("svc-q") => {
            let q = args.get(2).cloned().unwrap_or_default();
            let limit = opt(&args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(20);
            let t = Instant::now();
            match sortwyn_proto::client::call(&sortwyn_proto::Request::Search { q, limit, sort: Default::default(), desc: false, hidden: true }) {
                Ok(sortwyn_proto::Reply::Results { total, approx, ms, items }) => {
                    for i in &items { println!("{:>10}  {}", if i.dir { "<folder>".into() } else { human(i.size) }, i.path); }
                    println!("-- {total}{} matches · service {ms:.1} ms · round trip {:.1} ms", if approx { "+" } else { "" }, t.elapsed().as_secs_f64() * 1000.0);
                    Ok(())
                }
                Ok(other) => Err(format!("{other:?}")),
                Err(e) => Err(e.to_string()),
            }
        }
        Some("selftest-live") => {
            let letter = args.get(2).and_then(|s| is_drive(s)).unwrap_or('C');
            let base = PathBuf::from(args.get(3).cloned().unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into()));
            let log = PathBuf::from(args.get(4).cloned().unwrap_or_else(|| "selftest_live.txt".into()));
            if selftest::run(letter, &base, &log) { Ok(()) } else { Err("self-test failed".into()) }
        }
        _ => Err("usage:\n  sortwyn index <C: | folder> [--snap file]\n  sortwyn q \"<query>\" [--sort name|path|size|date] [--desc] [--limit N] [--json] [--snap file]".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
