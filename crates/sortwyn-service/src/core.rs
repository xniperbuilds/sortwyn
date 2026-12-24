//! The index the service keeps: every fixed NTFS drive, kept live from the change journals,
//! saved to a snapshot that only SYSTEM and Administrators can read (it lists every user's files).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};

use sortwyn_index::usn::{catch_up, CatchUp, Journal};
use sortwyn_index::{ntfs, snapshot, Index};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, GetDriveTypeW, GetLogicalDrives};

const DRIVE_FIXED: u32 = 3;

pub struct State {
    pub idx: RwLock<Index>,
    pub ready: AtomicBool,
    pub stop: AtomicBool,
    pub dirty: AtomicBool,
    /// Bumped whenever row numbers change (rebuild / compaction): per-user permission caches key on it.
    pub epoch: AtomicU64,
    journals: Mutex<Vec<Journal>>,
    pub log: Mutex<Vec<String>>,
}

impl State {
    pub fn new() -> State {
        State {
            idx: RwLock::new(Index::default()),
            ready: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            epoch: AtomicU64::new(1),
            journals: Mutex::new(vec![]),
            log: Mutex::new(vec![]),
        }
    }
    pub fn note(&self, s: String) {
        eprintln!("{s}");
        let mut l = self.log.lock().unwrap();
        l.push(s);
        if l.len() > 200 { l.remove(0); }
    }
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")).join("Sortwyn")
}

/// Creates the data folder readable only by SYSTEM and Administrators. Existing folder: left as is.
fn ensure_private_dir(p: &std::path::Path) {
    if p.exists() { return; }
    let w: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let sddl: Vec<u16> = "D:P(A;OICI;GA;;;SY)(A;OICI;GA;;;BA)".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut psd = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut psd, std::ptr::null_mut()) != 0 {
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: psd, bInheritHandle: 0 };
            CreateDirectoryW(w.as_ptr(), &sa);
            windows_sys::Win32::Foundation::LocalFree(psd as _);
        }
    }
}

pub fn fixed_ntfs_drives() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| (b'A' + i) as char)
        .filter(|l| {
            let root: Vec<u16> = format!("{l}:\\").encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
        })
        .filter(|l| sortwyn_index::usn::volume_info(*l).is_some_and(|(_, _, fs)| fs == "NTFS"))
        .collect()
}

fn letters_of(idx: &Index) -> Vec<char> {
    idx.volumes().iter().filter_map(|v| v.root.chars().next()).collect()
}

fn build(state: &State, letters: &[char]) -> Index {
    let mut all = Index::default();
    for l in letters {
        let t = Instant::now();
        match ntfs::index_volume(*l) {
            Ok(i) => {
                state.note(format!("indexed {l}: {} items in {:.1}s", i.len(), t.elapsed().as_secs_f64()));
                all.merge(i);
            }
            Err(e) => state.note(format!("index {l}: {e}")),
        }
    }
    all
}

fn open_journals(state: &State, idx: &Index) {
    let mut js = vec![];
    for (i, v) in idx.volumes().iter().enumerate() {
        let Some(l) = v.root.chars().next() else { continue };
        match Journal::open(l, i as u8) {
            Ok(j) => js.push(j),
            Err(e) => state.note(format!("journal {l}: {e} (this drive will not update live)")),
        }
    }
    *state.journals.lock().unwrap() = js;
}

fn save(state: &State) {
    let path = data_dir().join("index.swix");
    {
        let mut w = state.idx.write().unwrap();
        if w.garbage_ratio() > 0.0 || w.len() != w.live_len() {
            w.compact();
            state.epoch.fetch_add(1, Ordering::SeqCst);
        }
    }
    let r = state.idx.read().unwrap();
    match snapshot::save(&r, &path) {
        Ok(()) => { state.dirty.store(false, Ordering::SeqCst); state.note(format!("snapshot saved ({} items)", r.live_len())); }
        Err(e) => state.note(format!("snapshot save failed: {e}")),
    }
}

/// Loads (or builds) the index, then keeps it live until `state.stop`.
pub fn run(state: &State) {
    let dir = data_dir();
    ensure_private_dir(&dir);
    let want = fixed_ntfs_drives();
    state.note(format!("drives: {want:?}"));

    let snap = dir.join("index.swix");
    let loaded = snapshot::load(&snap).ok().filter(|i| letters_of(i) == want);
    let (idx, fresh) = match loaded {
        Some(i) => { state.note(format!("snapshot loaded: {} items", i.live_len())); (i, false) }
        None => (build(state, &want), true),
    };
    *state.idx.write().unwrap() = idx;
    open_journals(state, &state.idx.read().unwrap());
    state.ready.store(true, Ordering::SeqCst);
    state.note("ready".into());
    if fresh { save(state); } // next start is instant

    let mut last_save = Instant::now();
    while !state.stop.load(Ordering::SeqCst) {
        let mut rescan = None;
        {
            let mut js = state.journals.lock().unwrap();
            for j in js.iter_mut() {
                let mut w = state.idx.write().unwrap();
                match catch_up(&mut w, j) {
                    Ok(CatchUp::Applied(0)) => {}
                    Ok(CatchUp::Applied(_)) => state.dirty.store(true, Ordering::SeqCst),
                    Ok(CatchUp::Rescan(why)) => { rescan = Some(why); break; }
                    Err(e) => state.note(format!("journal {}: {e}", j.letter)),
                }
            }
        }
        if let Some(why) = rescan {
            state.note(format!("rescan: {why}"));
            let fresh = build(state, &fixed_ntfs_drives()); // built without holding the lock: searches keep working
            *state.idx.write().unwrap() = fresh;
            state.epoch.fetch_add(1, Ordering::SeqCst);
            open_journals(state, &state.idx.read().unwrap());
            state.dirty.store(true, Ordering::SeqCst);
        }
        if state.dirty.load(Ordering::SeqCst) && last_save.elapsed() > Duration::from_secs(600) {
            save(state);
            last_save = Instant::now();
        }
        // lazy: 500 ms poll (a no-change catch_up costs ~0 ms). Upgrade: block on the journal.
        std::thread::sleep(Duration::from_millis(500));
    }
    save(state);
}
