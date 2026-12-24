//! Notes (plan §18.1): ProfileVault's notes, expanded. Every note is stored encrypted with Windows
//! DPAPI (locked to this Windows account, no password to remember) in
//! %LOCALAPPDATA%\Sortwyn\notes.db. Templates (login, card, Wi-Fi …) are just named fields;
//! a note can be attached to a file or folder; temporary notes delete themselves.
// lazy: file notes are linked by path (a move outside Sortwyn loses the link). Upgrade: NTFS file
// id from the service index, like the Library.
// lazy: no optional master password yet (DPAPI only). Upgrade: Argon2 + AES-GCM vault key.
use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Field { pub label: String, pub value: String, #[serde(default)] pub secret: bool }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Note {
    pub id: i64,
    /// free | checklist | temp | accounts | copyboard | login | card | bank | wifi | licence | identity | server | crypto | apikey
    pub kind: String,
    pub title: String,
    pub body: String,
    pub fields: Vec<Field>,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub color: String,
    /// file or folder this note is about
    pub path: Option<String>,
    /// unix seconds; the note deletes itself after this (temporary notes)
    pub expires: Option<i64>,
    pub created: i64,
    pub updated: i64,
}

// ---------------- DPAPI ----------------
mod dpapi {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    // ties the data to Sortwyn as well as to the Windows account
    const ENTROPY: &[u8] = b"Sortwyn notes v1";

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB { CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 } }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        let (inp, ent) = (blob(plain), blob(ENTROPY));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        unsafe {
            if CryptProtectData(&inp, std::ptr::null(), &ent, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 { return None; }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }
    pub fn unprotect(enc: &[u8]) -> Option<Vec<u8>> {
        let (inp, ent) = (blob(enc), blob(ENTROPY));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        unsafe {
            if CryptUnprotectData(&inp, std::ptr::null_mut(), &ent, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 { return None; }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }
}

// ---------------- store ----------------
fn db_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Sortwyn").join("notes.db")
}
fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

pub struct Store { conn: Connection }

impl Store {
    pub fn open_at(path: &std::path::Path) -> rusqlite::Result<Store> {
        if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY AUTOINCREMENT, data BLOB NOT NULL, updated INTEGER NOT NULL, expires INTEGER);")?;
        Ok(Store { conn })
    }
    /// All notes, decrypted. Expired temporary notes are deleted on the way.
    pub fn all(&self) -> Result<Vec<Note>, String> {
        let t = now();
        self.conn.execute("DELETE FROM notes WHERE expires IS NOT NULL AND expires < ?1", params![t]).map_err(|e| e.to_string())?;
        let mut st = self.conn.prepare("SELECT id, data FROM notes").map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))).map_err(|e| e.to_string())?;
        let mut out = vec![];
        for row in rows.flatten() {
            // a note that cannot be decrypted (copied from another PC/account) is skipped, never lost
            if let Some(mut n) = dpapi::unprotect(&row.1).and_then(|p| serde_json::from_slice::<Note>(&p).ok()) { n.id = row.0; out.push(n); }
        }
        out.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.cmp(&a.updated)));
        Ok(out)
    }
    pub fn save(&self, mut n: Note) -> Result<Note, String> {
        let t = now();
        if n.created == 0 { n.created = t; }
        n.updated = t;
        n.title = n.title.trim().chars().take(200).collect();
        n.tags = n.tags.iter().map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).take(20).collect();
        n.fields.retain(|f| !f.label.trim().is_empty() || !f.value.is_empty());
        if n.kind == "temp" && n.expires.is_none() { n.expires = Some(t + 24 * 3600); }
        if n.kind != "temp" { n.expires = None; }
        let enc = dpapi::protect(&serde_json::to_vec(&n).map_err(|e| e.to_string())?).ok_or("Windows could not lock the note.")?;
        if n.id > 0 {
            let c = self.conn.execute("UPDATE notes SET data=?1, updated=?2, expires=?3 WHERE id=?4", params![enc, t, n.expires, n.id]).map_err(|e| e.to_string())?;
            if c == 0 { return Err("That note no longer exists.".into()); }
        } else {
            self.conn.execute("INSERT INTO notes (data, updated, expires) VALUES (?1, ?2, ?3)", params![enc, t, n.expires]).map_err(|e| e.to_string())?;
            n.id = self.conn.last_insert_rowid();
        }
        Ok(n)
    }
    pub fn delete(&self, id: i64) -> Result<(), String> {
        self.conn.execute("DELETE FROM notes WHERE id=?1", params![id]).map(|_| ()).map_err(|e| e.to_string())
    }
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);
fn with<T>(f: impl FnOnce(&Store) -> Result<T, String>) -> Result<T, String> {
    let mut g = STORE.lock().unwrap();
    if g.is_none() { *g = Some(Store::open_at(&db_path()).map_err(|e| format!("Notes could not be opened: {e}"))?); }
    f(g.as_ref().unwrap())
}

// ---------------- commands ----------------
#[tauri::command]
pub fn notes_list() -> Result<Vec<Note>, String> { with(|s| s.all()) }

#[tauri::command]
pub fn notes_save(note: Note) -> Result<Note, String> { with(|s| s.save(note)) }

#[tauri::command]
pub fn notes_delete(id: i64) -> Result<(), String> { with(|s| s.delete(id)) }

/// Paths (lower-case) that have a note — for the 📝 mark in search results.
#[tauri::command]
pub fn notes_paths() -> Result<Vec<String>, String> {
    with(|s| Ok(s.all()?.into_iter().filter_map(|n| n.path.map(|p| p.to_lowercase())).collect()))
}

/// Writes every note, readable, to Documents\Sortwyn notes <date>.json and returns the path.
/// (Decrypted on purpose: it is the user's own backup/transfer copy.)
#[tauri::command]
pub fn notes_export() -> Result<String, String> {
    let all = with(|s| s.all())?;
    let docs = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Documents");
    let p = docs.join(format!("Sortwyn notes {}.json", now()));
    std::fs::write(&p, serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().into_owned())
}

/// Adds notes from an export file (new ids; nothing is overwritten).
#[tauri::command]
pub fn notes_import(path: String) -> Result<usize, String> {
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let list: Vec<Note> = serde_json::from_slice(&bytes).map_err(|_| "That is not a Sortwyn notes export.".to_string())?;
    with(|s| { let mut n = 0; for mut x in list { x.id = 0; s.save(x)?; n += 1; } Ok(n) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_encrypted() {
        let p = std::env::temp_dir().join(format!("sw_notes_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let s = Store::open_at(&p).unwrap();
        let n = s.save(Note { kind: "login".into(), title: "Bank".into(), fields: vec![Field { label: "Password".into(), value: "hunter2-secret".into(), secret: true }], ..Default::default() }).unwrap();
        assert!(n.id > 0);
        // nothing readable on disk
        drop(s);
        let raw = std::fs::read(&p).unwrap();
        assert!(!raw.windows(14).any(|w| w == b"hunter2-secret"), "secret must not be stored in plain text");
        let s = Store::open_at(&p).unwrap();
        let all = s.all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].fields[0].value, "hunter2-secret");
        // temporary note that already expired disappears
        let mut t = s.save(Note { kind: "temp".into(), title: "otp".into(), ..Default::default() }).unwrap();
        assert!(t.expires.is_some());
        t.expires = Some(1);
        let enc = dpapi::protect(&serde_json::to_vec(&t).unwrap()).unwrap();
        s.conn.execute("UPDATE notes SET data=?1, expires=1 WHERE id=?2", params![enc, t.id]).unwrap();
        assert_eq!(s.all().unwrap().len(), 1);
        s.delete(n.id).unwrap();
        assert!(s.all().unwrap().is_empty());
        drop(s);
        let _ = std::fs::remove_file(&p);
    }
}
