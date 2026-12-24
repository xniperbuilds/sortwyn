//! Moving one file, safely. Never overwrites: a name already taken becomes "name (2).ext".
//! Same drive = a rename (instant, atomic). Another drive = copy, compare both copies byte-for-byte
//! (xxh3 hash), and only then remove the original.
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CopyFileW, CreateFileW, DeleteFileW, GetFileAttributesW, GetVolumePathNameW, MoveFileExW, SetFileAttributesW, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_READONLY, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
};

const ERROR_FILE_EXISTS: u32 = 80;
const ERROR_ALREADY_EXISTS: u32 = 183;
const ERROR_SHARING_VIOLATION: u32 = 32;
const ERROR_LOCK_VIOLATION: u32 = 33;
const DELETE: u32 = 0x0001_0000;

fn w(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    // long paths: \\?\ prefix lets Windows go past 260 characters
    let s = p.as_os_str().to_string_lossy();
    let long = if s.len() > 240 && !s.starts_with(r"\\?\") { format!(r"\\?\{s}") } else { s.into_owned() };
    std::ffi::OsStr::new(&long).encode_wide().chain(std::iter::once(0)).collect()
}

fn volume_of(p: &Path) -> Option<String> {
    let mut buf = [0u16; 300];
    let ok = unsafe { GetVolumePathNameW(w(p).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    // a long path is passed as \\?\C:\…, and Windows then answers \\?\C:\ — the same volume as C:\
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]).to_lowercase().trim_start_matches(r"\\?\").to_string())
}

/// Deletes a file even when it is read-only (copies keep that flag). On failure the flag is put back.
fn delete_file(p: &Path) -> Result<(), u32> {
    let wp = w(p);
    unsafe {
        let a = GetFileAttributesW(wp.as_ptr());
        let ro = a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_READONLY != 0;
        if ro { SetFileAttributesW(wp.as_ptr(), a & !FILE_ATTRIBUTE_READONLY); }
        if DeleteFileW(wp.as_ptr()) != 0 { return Ok(()); }
        let e = GetLastError();
        if ro { SetFileAttributesW(wp.as_ptr(), a); }
        Err(e)
    }
}

pub fn same_volume(a: &Path, b: &Path) -> bool {
    matches!((volume_of(a), volume_of(b)), (Some(x), Some(y)) if x == y)
}

/// Is another program holding the file open? (we ask for exclusive access and let go at once)
pub fn in_use(p: &Path) -> bool {
    let h = unsafe { CreateFileW(w(p).as_ptr(), GENERIC_READ | DELETE, 0, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        let e = unsafe { GetLastError() };
        return e == ERROR_SHARING_VIOLATION || e == ERROR_LOCK_VIOLATION;
    }
    unsafe { CloseHandle(h) };
    false
}

/// `name`, or `name (2).ext`, `name (3).ext` … whichever is free in `dir`.
pub fn free_name(dir: &Path, name: &str, start: u32) -> PathBuf {
    if start <= 1 && !dir.join(name).exists() { return dir.join(name); }
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 => (&name[..i], &name[i..]), _ => (name, "") };
    let mut n = start.max(2);
    loop {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() { return p; }
        n += 1;
    }
}

pub fn hash_file(p: &Path) -> std::io::Result<u64> {
    let mut f = File::open(p)?;
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        h.update(&buf[..n]);
    }
    Ok(h.digest())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Moved { pub dst: PathBuf, pub copied_across_drives: bool, pub hash: Option<u64> }

/// Moves `src` into `dst_dir` (created if needed) under `name`. `force_copy` exercises the
/// cross-drive path in tests.
pub fn move_into(src: &Path, dst_dir: &Path, name: &str, force_copy: bool) -> Result<Moved, String> {
    if !src.exists() { return Err("the file is gone".into()); }
    std::fs::create_dir_all(dst_dir).map_err(|e| format!("cannot create {}: {e}", dst_dir.display()))?;
    if !force_copy && same_volume(src, dst_dir) {
        let mut attempt = 1;
        loop {
            let dst = free_name(dst_dir, name, attempt);
            // flags 0: no MOVEFILE_REPLACE_EXISTING — an existing target makes this fail, never overwrite
            if unsafe { MoveFileExW(w(src).as_ptr(), w(&dst).as_ptr(), 0) } != 0 {
                return Ok(Moved { dst, copied_across_drives: false, hash: None });
            }
            let e = unsafe { GetLastError() };
            if (e == ERROR_ALREADY_EXISTS || e == ERROR_FILE_EXISTS) && attempt < 1000 { attempt += 1; continue; }
            return Err(match e { ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => "open in another program".into(), 5 => "access denied".into(), _ => format!("Windows error {e}") });
        }
    }
    // across drives: copy, verify, then remove the original
    let before = hash_file(src).map_err(|e| format!("cannot read: {e}"))?;
    let mut attempt = 1;
    let dst = loop {
        let dst = free_name(dst_dir, name, attempt);
        if unsafe { CopyFileW(w(src).as_ptr(), w(&dst).as_ptr(), 1 /* fail if it exists */) } != 0 { break dst; }
        let e = unsafe { GetLastError() };
        if (e == ERROR_ALREADY_EXISTS || e == ERROR_FILE_EXISTS) && attempt < 1000 { attempt += 1; continue; }
        return Err(format!("copy failed (Windows error {e})"));
    };
    match hash_file(&dst) {
        Ok(after) if after == before => {}
        _ => {
            let _ = delete_file(&dst);
            return Err("the copy did not match the original — nothing was moved".into());
        }
    }
    if let Err(e) = delete_file(src) {
        let _ = delete_file(&dst); // keep exactly one copy: the original
        return Err(format!("could not remove the original (Windows error {e}) — nothing was moved"));
    }
    Ok(Moved { dst, copied_across_drives: true, hash: Some(before) })
}
