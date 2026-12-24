//! Folder-walk source: works on any file system (FAT32, exFAT, network shares) and without admin.
//! Slower than the MFT read. Never follows junctions or symlinks (loops, double counting).
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::index::{Change, Index, IndexBuilder, VolumeInfo, FLAG_DIR, FLAG_HIDDEN, FLAG_LOSSY, FLAG_SYSTEM};

fn flags_of(attrs: u32, lossy: bool) -> u8 {
    let mut f = 0u8;
    if attrs & ATTR_DIRECTORY != 0 { f |= FLAG_DIR; }
    if attrs & ATTR_HIDDEN != 0 { f |= FLAG_HIDDEN; }
    if attrs & ATTR_SYSTEM != 0 { f |= FLAG_SYSTEM; }
    if lossy { f |= FLAG_LOSSY; }
    f
}

/// Makes the index match the disk for one folder of a walked volume (`rel` is relative to the
/// volume root, "" = the root). New sub-folders are indexed fully; vanished entries are deleted
/// with everything under them. Returns how many changes were applied.
pub fn reconcile(idx: &mut Index, vol: u8, rel: &str) -> usize {
    let mut next = idx.next_key(vol);
    reconcile_inner(idx, vol, rel.trim_matches(['\\', '/']), &mut next)
}

fn reconcile_inner(idx: &mut Index, vol: u8, rel: &str, next: &mut u64) -> usize {
    let Some(folder) = idx.row_by_path(vol, rel) else {
        // folder itself is new: reconcile its parent, which adds it (and its contents)
        return match rel.rfind(['\\', '/']) {
            Some(i) => reconcile_inner(idx, vol, &rel[..i], next),
            None if rel.is_empty() => 0,
            None => reconcile_inner(idx, vol, "", next),
        };
    };
    let root = idx.volumes()[vol as usize].root.clone();
    let abs = if rel.is_empty() { PathBuf::from(&root) } else { Path::new(&root).join(rel) };
    let mut n = 0;
    let Ok(rd) = std::fs::read_dir(&abs) else {
        if let Some(r) = folder { n += idx.delete_tree(vol, r); }
        return n;
    };
    // what is on disk now
    let mut disk: HashMap<String, (String, std::fs::Metadata)> = HashMap::new();
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let os = e.file_name();
        let name = os.to_string_lossy().into_owned();
        disk.insert(name.to_lowercase(), (name, md));
    }
    let parent_key = folder.map(|r| idx.key_of(r)).unwrap_or(0);
    for child in idx.children(vol, folder) {
        let e = idx.entry(child);
        match disk.remove(&e.name.to_lowercase()) {
            None => n += idx.delete_tree(vol, child),
            Some((name, md)) => {
                let key = idx.key_of(child);
                let fl = flags_of(md.file_attributes(), false);
                if name != e.name {
                    n += idx.apply(&Change::Upsert { vol, key, parent_key, name, flags: fl }) as usize;
                }
                let size = if fl & FLAG_DIR != 0 { 0 } else { md.file_size() };
                n += idx.apply(&Change::Meta { vol, key, size, mtime: md.last_write_time() as i64, flags: fl }) as usize;
            }
        }
    }
    for (_, (name, md)) in disk {
        let attrs = md.file_attributes();
        let fl = flags_of(attrs, false);
        let key = *next;
        *next += 1;
        idx.apply(&Change::Upsert { vol, key, parent_key, name: name.clone(), flags: fl });
        let size = if fl & FLAG_DIR != 0 { 0 } else { md.file_size() };
        idx.apply(&Change::Meta { vol, key, size, mtime: md.last_write_time() as i64, flags: fl });
        n += 1;
        if fl & FLAG_DIR != 0 && attrs & ATTR_REPARSE == 0 {
            let sub = if rel.is_empty() { name } else { format!("{rel}\\{name}") };
            n += reconcile_inner(idx, vol, &sub, next);
        }
    }
    n
}

/// Watches a walked volume's root for changes (ReadDirectoryChangesW, whole tree).
pub struct FolderWatcher {
    h: windows_sys::Win32::Foundation::HANDLE,
}

unsafe impl Send for FolderWatcher {}

impl Drop for FolderWatcher {
    fn drop(&mut self) { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.h) }; }
}

impl FolderWatcher {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        use windows_sys::Win32::Storage::FileSystem::*;
        let w: Vec<u16> = root.as_os_str().encode_wide_null();
        let h = unsafe {
            CreateFileW(w.as_ptr(), 0x1 /* FILE_LIST_DIRECTORY */, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, std::ptr::null_mut())
        };
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE { return Err(std::io::Error::last_os_error()); }
        Ok(FolderWatcher { h })
    }

    /// Blocks until something changes; returns the folders (relative, "" = root) to reconcile.
    /// An overflowed buffer returns `[""]` (reconcile everything).
    pub fn wait(&self) -> std::io::Result<Vec<String>> {
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut buf = vec![0u32; 16 * 1024]; // u32 for DWORD alignment
        let mut got = 0u32;
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        let ok = unsafe {
            ReadDirectoryChangesW(self.h, buf.as_mut_ptr() as *mut _, (buf.len() * 4) as u32, 1, filter, &mut got, std::ptr::null_mut(), None)
        };
        if ok == 0 { return Err(std::io::Error::last_os_error()); }
        if got == 0 { return Ok(vec![String::new()]); }
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, got as usize) };
        let mut folders: Vec<String> = vec![];
        let mut o = 0usize;
        loop {
            if o + 12 > bytes.len() { break; }
            let next = u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(bytes[o + 8..o + 12].try_into().unwrap()) as usize;
            if o + 12 + len > bytes.len() { break; }
            let units: Vec<u16> = bytes[o + 12..o + 12 + len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let path = String::from_utf16_lossy(&units);
            let parent = path.rfind('\\').map(|i| path[..i].to_string()).unwrap_or_default();
            if !folders.contains(&parent) { folders.push(parent); }
            if next == 0 { break; }
            o += next;
        }
        Ok(folders)
    }
}

trait WideNull { fn encode_wide_null(&self) -> Vec<u16>; }
impl WideNull for std::ffi::OsStr {
    fn encode_wide_null(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
}

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;

#[derive(Default, Debug)]
pub struct WalkStats {
    pub rows: usize,
    pub unreadable_dirs: usize,
    pub skipped_reparse: usize,
}

/// Indexes everything under `root` (the root folder itself is not a row).
pub fn index_folder(root: &Path) -> (Index, WalkStats) {
    let root_str = root.to_string_lossy().trim_end_matches('\\').to_string();
    let root_str = if root_str.ends_with(':') { format!("{root_str}\\") } else { root_str };
    let info = VolumeInfo { root: root_str, serial: 0, label: String::new(), fs: String::new(), usn_journal_id: 0, next_usn: 0 };
    let mut b = IndexBuilder::new(info);
    let mut st = WalkStats::default();
    // (folder path, its key); key 0 = the root
    let mut stack: Vec<(PathBuf, u64)> = vec![(root.to_path_buf(), 0)];
    let mut next_key = 1u64;
    while let Some((dir, dkey)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { st.unreadable_dirs += 1; continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let attrs = md.file_attributes();
            // From the attributes, not md.is_dir(): std reports a junction as a symlink, not a dir.
            let is_dir = attrs & ATTR_DIRECTORY != 0;
            let os = e.file_name();
            let (name, lossy) = match os.to_str() { Some(s) => (s.to_owned(), false), None => (os.to_string_lossy().into_owned(), true) };
            let mut flags = 0u8;
            if is_dir { flags |= FLAG_DIR; }
            if attrs & ATTR_HIDDEN != 0 { flags |= FLAG_HIDDEN; }
            if attrs & ATTR_SYSTEM != 0 { flags |= FLAG_SYSTEM; }
            if lossy { flags |= FLAG_LOSSY; }
            let key = next_key;
            next_key += 1;
            b.push(key, dkey, &name, if is_dir { 0 } else { md.file_size() }, md.last_write_time() as i64, flags);
            if is_dir {
                if attrs & ATTR_REPARSE != 0 { st.skipped_reparse += 1; } else { stack.push((e.path(), key)); }
            }
        }
    }
    st.rows = b.len();
    (b.finish(), st)
}
