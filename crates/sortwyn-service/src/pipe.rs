//! Named-pipe server. Each search runs on the shared index, then every result is checked against
//! the *asking user's* rights (can they list the folder it sits in?) while impersonating them, so
//! nobody sees names of files they could not open in Explorer. Answers are cached per user + folder.
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sortwyn_index::query::{Query, SearchOptions, SortBy};
use sortwyn_proto::{Item, Reply, Request, Sort, VolumeStatus, MAX_LIMIT, PIPE_NAME};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::{GetTokenInformation, RevertToSelf, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, ImpersonateNamedPipeClient, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use crate::core::State;

/// SYSTEM + Administrators full; interactive users read/write (to send a query); no network logons.
const SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";
const FILE_LIST_DIRECTORY: u32 = 0x1;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_PIPE_CONNECTED: u32 = 535;
/// Above this many matches the total is reported unfiltered (approx) to keep big queries fast.
const EXACT_FILTER_LIMIT: usize = 20_000;

/// user SID -> (epoch, folder row -> may list)
type PermCache = Mutex<HashMap<String, (u64, HashMap<u32, bool>)>>;

fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

pub fn serve(state: Arc<State>) {
    let cache: Arc<PermCache> = Arc::new(Mutex::new(HashMap::new()));
    let name = w(PIPE_NAME);
    let sddl = w(SDDL);
    let mut psd = null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut psd, null_mut()) } == 0 {
        state.note(format!("pipe: SDDL failed {}", unsafe { GetLastError() }));
        return;
    }
    let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: psd, bInheritHandle: 0 };
    while !state.stop.load(Ordering::SeqCst) {
        let h = unsafe {
            CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES, 1 << 20, 1 << 16, 0, &sa)
        };
        if h == INVALID_HANDLE_VALUE {
            state.note(format!("pipe: create failed {}", unsafe { GetLastError() }));
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        }
        let ok = unsafe { ConnectNamedPipe(h, null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !ok || state.stop.load(Ordering::SeqCst) {
            unsafe { CloseHandle(h) };
            continue;
        }
        let (st, ca) = (state.clone(), cache.clone());
        let hv = h as usize; // HANDLE is a raw pointer; move it as an integer
        std::thread::spawn(move || handle(&st, &ca, hv as HANDLE));
    }
    unsafe { LocalFree(psd as _) };
}

/// Wakes the blocking ConnectNamedPipe so `serve` sees the stop flag.
pub fn poke() {
    let name = w(PIPE_NAME);
    let h = unsafe { CreateFileW(name.as_ptr(), 0, 0, null(), OPEN_EXISTING, 0, null_mut()) };
    if h != INVALID_HANDLE_VALUE { unsafe { CloseHandle(h) }; }
}

fn read_msg(h: HANDLE) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let mut got = 0u32;
        let ok = unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut got, null_mut()) };
        out.extend_from_slice(&buf[..got as usize]);
        if out.len() > 64 * 1024 { return None; } // requests are tiny; refuse floods
        if ok != 0 { return Some(out); }
        if unsafe { GetLastError() } != ERROR_MORE_DATA { return None; }
    }
}

fn caller_sid() -> Option<String> {
    unsafe {
        let mut tok = null_mut();
        if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut tok) == 0 { return None; }
        let mut buf = vec![0u8; 256];
        let mut need = 0u32;
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut need);
        CloseHandle(tok);
        if ok == 0 { return None; }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut s) == 0 { return None; }
        let mut n = 0;
        while *s.add(n) != 0 { n += 1; }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s as _);
        Some(out)
    }
}

/// Can the impersonated user list this folder?
fn may_list(path: &str) -> bool {
    let p = w(path);
    let h = unsafe {
        CreateFileW(p.as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, null_mut())
    };
    if h == INVALID_HANDLE_VALUE { false } else { unsafe { CloseHandle(h) }; true }
}

fn handle(state: &State, cache: &PermCache, h: HANDLE) {
    let reply = match read_msg(h).and_then(|b| serde_json::from_slice::<Request>(&b).ok()) {
        None => Reply::Error { message: "bad request".into() },
        Some(Request::Status) => {
            let idx = state.idx.read().unwrap();
            Reply::Status {
                ready: state.ready.load(Ordering::SeqCst),
                items: idx.live_len(),
                volumes: idx.volumes().iter().map(|v| VolumeStatus { root: v.root.clone(), label: v.label.clone(), fs: v.fs.clone(), live: v.usn_journal_id != 0 }).collect(),
                version: env!("CARGO_PKG_VERSION").into(),
            }
        }
        Some(Request::Search { q, limit, sort, desc, hidden }) => search(state, cache, h, &q, limit.min(MAX_LIMIT), sort, desc, hidden),
    };
    let body = serde_json::to_vec(&reply).unwrap_or_default();
    let mut wr = 0u32;
    unsafe {
        WriteFile(h, body.as_ptr(), body.len() as u32, &mut wr, null_mut());
        FlushFileBuffers(h);
        DisconnectNamedPipe(h);
        CloseHandle(h);
    }
}

#[allow(clippy::too_many_arguments)]
fn search(state: &State, cache: &PermCache, pipe: HANDLE, q: &str, limit: usize, sort: Sort, desc: bool, hidden: bool) -> Reply {
    if !state.ready.load(Ordering::SeqCst) { return Reply::Error { message: "index is being built".into() }; }
    let query = match Query::parse(q) { Ok(x) => x, Err(e) => return Reply::Error { message: e.0 } };
    let t = Instant::now();
    let idx = state.idx.read().unwrap();
    let sort = match sort { Sort::Name => SortBy::Name, Sort::Path => SortBy::Path, Sort::Size => SortBy::Size, Sort::Date => SortBy::Date };
    let (rows, total) = query.run(&idx, &SearchOptions { limit: usize::MAX, sort, descending: desc, include_hidden: hidden });

    // per-user visibility, decided while impersonating the caller
    if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 { return Reply::Error { message: "cannot identify caller".into() }; }
    let sid = caller_sid().unwrap_or_default();
    let epoch = state.epoch.load(Ordering::SeqCst);
    let mut all = cache.lock().unwrap();
    let entry = all.entry(sid).or_insert_with(|| (epoch, HashMap::new()));
    if entry.0 != epoch { *entry = (epoch, HashMap::new()); }
    let perms = &mut entry.1;
    let mut allowed = |row: u32| -> bool {
        match idx.parent_of(row) {
            None => true, // top level of a drive: the drive root is listable
            Some(p) => *perms.entry(p).or_insert_with(|| may_list(&idx.path(p))),
        }
    };
    let exact = rows.len() <= EXACT_FILTER_LIMIT;
    let mut items = vec![];
    let mut visible = 0usize;
    for &r in &rows {
        if items.len() >= limit && !exact { break; }
        if allowed(r) {
            visible += 1;
            if items.len() < limit {
                let e = idx.entry(r);
                items.push(Item { path: idx.path(r), name: e.name.to_string(), size: e.size, mtime: e.mtime, dir: e.is_dir(), inside: false, snippet: None });
            }
        }
    }
    drop(all);
    unsafe { RevertToSelf() };
    Reply::Results { total: if exact { visible } else { total }, approx: !exact, ms: t.elapsed().as_secs_f64() * 1000.0, items }
}
