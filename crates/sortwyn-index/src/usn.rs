//! NTFS change journal (USN): turns what Windows records about every create / rename / move /
//! delete / write into `Change`s for the live index, and replays what happened while we were off.
//! Needs an elevated process (it opens the volume). Read-only: nothing here writes to disk.
use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileBasicInfo, FileIdType, FileStandardInfo, GetFileInformationByHandleEx, GetVolumeInformationW,
    OpenFileById, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::index::{Change, Index, FLAG_DIR, FLAG_HIDDEN, FLAG_LOSSY, FLAG_SYSTEM};
use crate::ntfs::NtfsError;

const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;
const ERROR_HANDLE_EOF: u32 = 38;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_JOURNAL_DELETE_IN_PROGRESS: u32 = 1178;
const ERROR_JOURNAL_NOT_ACTIVE: u32 = 1179;
const ERROR_JOURNAL_ENTRY_DELETED: u32 = 1181;

const R_DATA: u32 = 0x1 | 0x2 | 0x4; // overwrite | extend | truncation
const R_CREATE: u32 = 0x100;
const R_DELETE: u32 = 0x200;
const R_RENAME_OLD: u32 = 0x1000;
const R_BASIC_INFO: u32 = 0x8000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;

#[repr(C)]
#[derive(Default)]
struct JournalData { id: u64, first_usn: i64, next_usn: i64, lowest_valid: i64, max_usn: i64, max_size: u64, delta: u64 }

#[repr(C)]
struct ReadData { start_usn: i64, reason_mask: u32, return_only_on_close: u32, timeout: u64, bytes_to_wait: u64, journal_id: u64 }

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

/// Label, serial and file system of `C:\`-style roots.
pub fn volume_info(letter: char) -> Option<(String, u32, String)> {
    let root = w(&format!("{}:\\", letter.to_ascii_uppercase()));
    let mut label = [0u16; 261];
    let mut fs = [0u16; 261];
    let (mut serial, mut maxlen, mut flags) = (0u32, 0u32, 0u32);
    let ok = unsafe { GetVolumeInformationW(root.as_ptr(), label.as_mut_ptr(), 261, &mut serial, &mut maxlen, &mut flags, fs.as_mut_ptr(), 261) };
    if ok == 0 { return None; }
    let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
    Some((s(&label), serial, s(&fs)))
}

pub struct Journal {
    h: HANDLE,
    pub letter: char,
    /// Which volume of the index this journal feeds.
    pub vol: u8,
    pub id: u64,
    pub first_usn: i64,
    pub next_usn: i64,
}

// The handle is only used through &self calls on one thread at a time.
unsafe impl Send for Journal {}

impl Drop for Journal {
    fn drop(&mut self) { unsafe { CloseHandle(self.h) }; }
}

/// What `catch_up` found.
#[derive(Debug, PartialEq, Eq)]
pub enum CatchUp {
    /// Index is current; this many changes were applied.
    Applied(usize),
    /// The journal no longer covers the gap (recreated or wrapped): rebuild the volume.
    Rescan(&'static str),
}

impl Journal {
    pub fn open(letter: char, vol: u8) -> Result<Journal, NtfsError> {
        let letter = letter.to_ascii_uppercase();
        let path = w(&format!(r"\\.\{letter}:"));
        let h = unsafe {
            CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, 0, null_mut())
        };
        if h == INVALID_HANDLE_VALUE {
            let e = unsafe { GetLastError() };
            return Err(if e == ERROR_ACCESS_DENIED { NtfsError::AccessDenied } else { NtfsError::Other(format!("open volume {letter}: error {e}")) });
        }
        let mut j = Journal { h, letter, vol, id: 0, first_usn: 0, next_usn: 0 };
        j.query()?;
        Ok(j)
    }

    pub fn query(&mut self) -> Result<(), NtfsError> {
        let mut d = JournalData::default();
        let mut got = 0u32;
        let ok = unsafe {
            DeviceIoControl(self.h, FSCTL_QUERY_USN_JOURNAL, null(), 0, &mut d as *mut _ as *mut c_void, std::mem::size_of::<JournalData>() as u32, &mut got, null_mut())
        };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            return Err(NtfsError::Other(match e {
                ERROR_JOURNAL_NOT_ACTIVE | ERROR_JOURNAL_DELETE_IN_PROGRESS => "change journal is not active on this volume".into(),
                _ => format!("query journal: error {e}"),
            }));
        }
        self.id = d.id;
        self.first_usn = d.first_usn.max(d.lowest_valid);
        self.next_usn = d.next_usn;
        Ok(())
    }

    /// Size, time and attributes of a file by its reference (works for any file on the volume).
    pub fn meta(&self, key: u64) -> Option<(u64, i64, u32, bool)> {
        unsafe {
            let mut d: FILE_ID_DESCRIPTOR = std::mem::zeroed();
            d.dwSize = std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32;
            d.Type = FileIdType;
            d.Anonymous.FileId = key as i64;
            let h = OpenFileById(self.h, &d, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), FILE_FLAG_BACKUP_SEMANTICS);
            if h == INVALID_HANDLE_VALUE { return None; }
            let mut st: FILE_STANDARD_INFO = std::mem::zeroed();
            let mut bi: FILE_BASIC_INFO = std::mem::zeroed();
            let ok1 = GetFileInformationByHandleEx(h, FileStandardInfo, &mut st as *mut _ as *mut c_void, std::mem::size_of::<FILE_STANDARD_INFO>() as u32);
            let ok2 = GetFileInformationByHandleEx(h, FileBasicInfo, &mut bi as *mut _ as *mut c_void, std::mem::size_of::<FILE_BASIC_INFO>() as u32);
            CloseHandle(h);
            (ok1 != 0 && ok2 != 0).then(|| (st.EndOfFile.max(0) as u64, bi.LastWriteTime, bi.FileAttributes, st.Directory != 0))
        }
    }

    /// Reads every record from `from` to the end of the journal (does not wait for new ones).
    /// Returns the changes and the usn to continue from.
    pub fn read_changes(&self, from: i64) -> Result<(Vec<Change>, i64), NtfsError> {
        let mut out = vec![];
        let mut refresh: Vec<u64> = vec![];
        let mut deleted: HashSet<u64> = HashSet::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut usn = from;
        loop {
            let rd = ReadData { start_usn: usn, reason_mask: u32::MAX, return_only_on_close: 0, timeout: 0, bytes_to_wait: 0, journal_id: self.id };
            let mut got = 0u32;
            let ok = unsafe {
                DeviceIoControl(self.h, FSCTL_READ_USN_JOURNAL, &rd as *const _ as *const c_void, std::mem::size_of::<ReadData>() as u32,
                    buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got, null_mut())
            };
            if ok == 0 {
                let e = unsafe { GetLastError() };
                if e == ERROR_HANDLE_EOF { break; }
                return Err(NtfsError::Other(if e == ERROR_JOURNAL_ENTRY_DELETED { "journal gap".into() } else { format!("read journal: error {e}") }));
            }
            if got < 8 { break; }
            let next = i64::from_le_bytes(buf[0..8].try_into().unwrap());
            let mut o = 8usize;
            while o + 60 <= got as usize {
                let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
                if len < 60 || o + len > got as usize { break; }
                let major = u16::from_le_bytes(buf[o + 4..o + 6].try_into().unwrap());
                if major == 2 {
                    let rec = &buf[o..o + len];
                    let key = u64::from_le_bytes(rec[8..16].try_into().unwrap());
                    let parent = u64::from_le_bytes(rec[16..24].try_into().unwrap());
                    let reason = u32::from_le_bytes(rec[40..44].try_into().unwrap());
                    let attrs = u32::from_le_bytes(rec[52..56].try_into().unwrap());
                    let nlen = u16::from_le_bytes(rec[56..58].try_into().unwrap()) as usize;
                    let noff = u16::from_le_bytes(rec[58..60].try_into().unwrap()) as usize;
                    if noff + nlen <= len {
                        let units: Vec<u16> = rec[noff..noff + nlen].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                        let (name, lossy) = match String::from_utf16(&units) {
                            Ok(s) => (s, false),
                            Err(_) => (String::from_utf16_lossy(&units), true),
                        };
                        let metafile = name.starts_with('$') && (parent & 0x0000_FFFF_FFFF_FFFF) == 5;
                        if !metafile && reason & R_RENAME_OLD == 0 {
                            if reason & R_DELETE != 0 {
                                deleted.insert(key);
                                out.push(Change::Delete { vol: self.vol, key });
                            } else {
                                deleted.remove(&key);
                                let mut flags = 0u8;
                                if attrs & 0x10 != 0 { flags |= FLAG_DIR; }
                                if attrs & 0x2 != 0 { flags |= FLAG_HIDDEN; }
                                if attrs & 0x4 != 0 { flags |= FLAG_SYSTEM; }
                                if lossy { flags |= FLAG_LOSSY; }
                                out.push(Change::Upsert { vol: self.vol, key, parent_key: parent, name, flags });
                                if reason & (R_DATA | R_CREATE | R_BASIC_INFO) != 0 { refresh.push(key); }
                            }
                        }
                    }
                }
                o += len;
            }
            if next == usn { break; }
            usn = next;
        }
        // one metadata read per changed file, after the batch (journal records repeat per write)
        refresh.sort_unstable();
        refresh.dedup();
        for key in refresh {
            if deleted.contains(&key) { continue; }
            if let Some((size, mtime, attrs, is_dir)) = self.meta(key) {
                let mut flags = if is_dir { FLAG_DIR } else { 0 };
                if attrs & 0x2 != 0 { flags |= FLAG_HIDDEN; }
                if attrs & 0x4 != 0 { flags |= FLAG_SYSTEM; }
                out.push(Change::Meta { vol: self.vol, key, size, mtime, flags });
            }
        }
        Ok((out, usn))
    }
}

/// Brings one volume of `idx` up to date with its journal. Call at start-up after loading a
/// snapshot, then periodically (or after a short wait) to stay live.
pub fn catch_up(idx: &mut Index, j: &mut Journal) -> Result<CatchUp, NtfsError> {
    j.query()?;
    let Some(v) = idx.volumes().get(j.vol as usize) else { return Err(NtfsError::Other("no such volume in index".into())) };
    if v.usn_journal_id != j.id { return Ok(CatchUp::Rescan("journal was recreated")); }
    if v.next_usn < j.first_usn { return Ok(CatchUp::Rescan("journal no longer covers the gap")); }
    let from = v.next_usn;
    let (changes, next) = match j.read_changes(from) {
        Ok(x) => x,
        Err(NtfsError::Other(m)) if m == "journal gap" => return Ok(CatchUp::Rescan("journal no longer covers the gap")),
        Err(e) => return Err(e),
    };
    let n = changes.iter().filter(|c| idx.apply(c)).count();
    if let Some(v) = idx.volume_mut(j.vol) { v.next_usn = next; }
    Ok(CatchUp::Applied(n))
}
