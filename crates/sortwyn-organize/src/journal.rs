//! The memory of everything Sortwyn moved (plan §6). Every move is written as "pending" BEFORE it
//! happens and "done" after, so a crash in between is repaired on the next start. Undo works on one
//! move, a batch, or a day.
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::mover;

pub struct Journal { db: Connection }

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Action {
    pub id: i64,
    pub batch: i64,
    pub ts: i64,
    pub src: String,
    pub dst: String,
    pub size: i64,
    pub status: String,
    pub reason: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Batch { pub id: i64, pub ts: i64, pub mode: String, pub moved: i64, pub undone: i64, pub failed: i64 }

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct UndoReport { pub restored: usize, pub missing: usize, pub failed: usize, pub messages: Vec<String> }

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Journal {
    pub fn open(path: &Path) -> rusqlite::Result<Journal> {
        if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
             CREATE TABLE IF NOT EXISTS batches(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, mode TEXT NOT NULL, root TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS actions(
               id INTEGER PRIMARY KEY, batch INTEGER NOT NULL REFERENCES batches(id), ts INTEGER NOT NULL,
               kind TEXT NOT NULL DEFAULT 'move', src TEXT NOT NULL, dst TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0,
               hash TEXT, status TEXT NOT NULL, reason TEXT NOT NULL DEFAULT '', error TEXT);
             CREATE TABLE IF NOT EXISTS keep(path TEXT PRIMARY KEY COLLATE NOCASE, ts INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS actions_batch ON actions(batch);
             CREATE INDEX IF NOT EXISTS actions_status ON actions(status);",
        )?;
        Ok(Journal { db })
    }

    pub fn default_path() -> PathBuf {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("journal.db")
    }

    /// `root`: the organize root this batch moves into (undo tidies empty folders only inside it).
    pub fn new_batch(&self, mode: &str, root: &Path) -> rusqlite::Result<i64> {
        self.db.execute("INSERT INTO batches(ts, mode, root) VALUES(?1, ?2, ?3)", params![now(), mode, root.to_string_lossy()])?;
        Ok(self.db.last_insert_rowid())
    }

    fn batch_root(&self, batch: i64) -> rusqlite::Result<PathBuf> {
        Ok(PathBuf::from(self.db.query_row("SELECT root FROM batches WHERE id=?1", [batch], |r| r.get::<_, String>(0))?))
    }

    /// Writes the intent first; the caller then moves and calls `done` / `failed`.
    pub fn begin(&self, batch: i64, src: &Path, planned_dst: &Path, size: u64, reason: &str) -> rusqlite::Result<i64> {
        self.db.execute(
            "INSERT INTO actions(batch, ts, src, dst, size, status, reason) VALUES(?1, ?2, ?3, ?4, ?5, 'pending', ?6)",
            params![batch, now(), src.to_string_lossy(), planned_dst.to_string_lossy(), size as i64, reason],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn done(&self, id: i64, dst: &Path, hash: Option<u64>) -> rusqlite::Result<()> {
        self.db.execute("UPDATE actions SET status='done', dst=?2, hash=?3 WHERE id=?1", params![id, dst.to_string_lossy(), hash.map(|h| format!("{h:016x}"))])?;
        Ok(())
    }

    pub fn failed(&self, id: i64, error: &str) -> rusqlite::Result<()> {
        self.db.execute("UPDATE actions SET status='failed', error=?2 WHERE id=?1", params![id, error])?;
        Ok(())
    }

    fn row(r: &rusqlite::Row) -> rusqlite::Result<Action> {
        Ok(Action { id: r.get(0)?, batch: r.get(1)?, ts: r.get(2)?, src: r.get(3)?, dst: r.get(4)?, size: r.get(5)?, status: r.get(6)?, reason: r.get(7)?, error: r.get(8)? })
    }
    const COLS: &'static str = "id, batch, ts, src, dst, size, status, reason, error";

    pub fn actions(&self, batch: i64) -> rusqlite::Result<Vec<Action>> {
        let mut st = self.db.prepare(&format!("SELECT {} FROM actions WHERE batch=?1 ORDER BY id", Self::COLS))?;
        let rows = st.query_map([batch], Self::row)?;
        rows.collect()
    }

    pub fn action(&self, id: i64) -> rusqlite::Result<Option<Action>> {
        self.db.query_row(&format!("SELECT {} FROM actions WHERE id=?1", Self::COLS), [id], Self::row).optional()
    }

    /// Newest first.
    pub fn batches(&self, limit: usize) -> rusqlite::Result<Vec<Batch>> {
        let mut st = self.db.prepare(
            "SELECT b.id, b.ts, b.mode,
               SUM(a.status='done'), SUM(a.status='undone'), SUM(a.status='failed')
             FROM batches b LEFT JOIN actions a ON a.batch=b.id GROUP BY b.id ORDER BY b.id DESC LIMIT ?1")?;
        let rows = st.query_map([limit as i64], |r| Ok(Batch {
            id: r.get(0)?, ts: r.get(1)?, mode: r.get(2)?,
            moved: r.get::<_, Option<i64>>(3)?.unwrap_or(0), undone: r.get::<_, Option<i64>>(4)?.unwrap_or(0), failed: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
        }))?;
        rows.collect()
    }

    /// Files the user moved back with Undo (Auto mode leaves them where they are).
    pub fn is_kept(&self, path: &Path) -> bool {
        self.db.query_row("SELECT 1 FROM keep WHERE path=?1", [path.to_string_lossy()], |_| Ok(())).optional().ok().flatten().is_some()
    }

    pub fn forget_kept(&self, path: &Path) -> rusqlite::Result<()> {
        self.db.execute("DELETE FROM keep WHERE path=?1", [path.to_string_lossy()])?;
        Ok(())
    }

    /// Where did this file go? Searches old and new paths (plan audit A3).
    pub fn find_moved(&self, text: &str, limit: usize) -> rusqlite::Result<Vec<Action>> {
        let like = format!("%{}%", text.replace('%', "").replace('_', "\\_"));
        let mut st = self.db.prepare(&format!("SELECT {} FROM actions WHERE status='done' AND (src LIKE ?1 ESCAPE '\\' OR dst LIKE ?1 ESCAPE '\\') ORDER BY id DESC LIMIT ?2", Self::COLS))?;
        let rows = st.query_map(params![like, limit as i64], Self::row)?;
        rows.collect()
    }

    /// Moves one file back to where it was. A file edited since is still brought back (it is the
    /// user's file); a file that is gone is reported, not invented.
    pub fn undo_action(&self, id: i64) -> rusqlite::Result<UndoReport> {
        let mut rep = UndoReport::default();
        let Some(a) = self.action(id)? else { return Ok(rep) };
        if a.status != "done" { return Ok(rep); }
        let (dst, src) = (PathBuf::from(&a.dst), PathBuf::from(&a.src));
        if !dst.exists() {
            rep.missing += 1;
            rep.messages.push(format!("{} is no longer at {}", src.file_name().unwrap_or_default().to_string_lossy(), dst.display()));
            return Ok(rep);
        }
        let back_dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match mover::move_into(&dst, &back_dir, &name, false) {
            Ok(m) => {
                self.db.execute("UPDATE actions SET status='undone' WHERE id=?1", [id])?;
                // the user put it back: Auto mode must never move this file again by itself
                self.db.execute("INSERT OR REPLACE INTO keep(path, ts) VALUES(?1, ?2)", params![m.dst.to_string_lossy(), now()])?;
                if m.dst != src { rep.messages.push(format!("{} was restored as {} (the old name was taken)", name, m.dst.display())); }
                remove_empty_dirs(&dst, &self.batch_root(a.batch)?);
                rep.restored += 1;
            }
            Err(e) => { rep.failed += 1; rep.messages.push(format!("{name}: {e}")); }
        }
        Ok(rep)
    }

    /// Undoes a whole batch, newest move first.
    pub fn undo_batch(&self, batch: i64) -> rusqlite::Result<UndoReport> {
        let mut total = UndoReport::default();
        let mut acts = self.actions(batch)?;
        acts.reverse();
        for a in acts.into_iter().filter(|a| a.status == "done") {
            let r = self.undo_action(a.id)?;
            total.restored += r.restored;
            total.missing += r.missing;
            total.failed += r.failed;
            total.messages.extend(r.messages);
        }
        Ok(total)
    }

    /// After a crash: decides what really happened to every "pending" move.
    pub fn recover(&self) -> rusqlite::Result<usize> {
        let mut st = self.db.prepare(&format!("SELECT {} FROM actions WHERE status='pending'", Self::COLS))?;
        let pend: Vec<Action> = st.query_map([], Self::row)?.collect::<Result<_, _>>()?;
        for a in &pend {
            let (src, dst) = (Path::new(&a.src), Path::new(&a.dst));
            match (src.exists(), dst.exists()) {
                (false, true) => { self.db.execute("UPDATE actions SET status='done' WHERE id=?1", [a.id])?; }
                // both: a cross-drive copy finished but the original was not removed -> keep the original
                (true, true) => {
                    let same = mover::hash_file(src).ok().zip(mover::hash_file(dst).ok()).is_some_and(|(x, y)| x == y);
                    if same { let _ = std::fs::remove_file(dst); }
                    self.db.execute("UPDATE actions SET status='failed', error='interrupted; original kept' WHERE id=?1", [a.id])?;
                }
                _ => { self.db.execute("UPDATE actions SET status='failed', error='interrupted before moving' WHERE id=?1", [a.id])?; }
            }
        }
        Ok(pend.len())
    }
}

/// Removes folders left empty by an undo, walking up while they are empty — only strictly inside
/// the batch's organize root (never the root itself, never anything outside it).
fn remove_empty_dirs(moved_file: &Path, root: &Path) {
    if root.as_os_str().is_empty() { return; }
    let root_l = root.to_string_lossy().to_lowercase();
    let mut d = moved_file.parent();
    while let Some(dir) = d {
        let dl = dir.to_string_lossy().to_lowercase();
        let inside = dl.len() > root_l.len() && dl.starts_with(&root_l) && dl.as_bytes()[root_l.trim_end_matches('\\').len()] == b'\\';
        if !inside || std::fs::remove_dir(dir).is_err() { break; } // remove_dir refuses non-empty folders
        d = dir.parent();
    }
}
