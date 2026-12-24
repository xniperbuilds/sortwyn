//! What the Sortwyn app and the index service say to each other over the local named pipe.
//! One JSON request per pipe message, one JSON reply per message. Read-only by design: no request
//! can change a file — the service only answers searches and status.
use serde::{Deserialize, Serialize};

pub const PIPE_NAME: &str = r"\\.\pipe\sortwyn-index-v1";
/// Biggest reply we produce (500 items with long paths fit easily).
pub const MAX_MSG: usize = 4 << 20;
pub const MAX_LIMIT: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Search { q: String, #[serde(default = "d_limit")] limit: usize, #[serde(default)] sort: Sort, #[serde(default)] desc: bool, #[serde(default = "d_true")] hidden: bool },
    Status,
}
fn d_limit() -> usize { 50 }
fn d_true() -> bool { true }

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Sort { #[default] Name, Path, Size, Date }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// FILETIME (100 ns since 1601 UTC), 0 = unknown
    pub mtime: i64,
    pub dir: bool,
    /// Found by the words inside the file, not by its name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inside: bool,
    /// Where the words were found (for "found inside" results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VolumeStatus { pub root: String, pub label: String, pub fs: String, pub live: bool }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
    Results { total: usize, approx: bool, ms: f64, items: Vec<Item> },
    Status { ready: bool, items: usize, volumes: Vec<VolumeStatus>, version: String },
    Error { message: String },
}

pub mod client {
    //! Blocking client used by the app and the CLI.
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, WriteFile, OPEN_EXISTING};
    use windows_sys::Win32::System::Pipes::{SetNamedPipeHandleState, WaitNamedPipeW, PIPE_READMODE_MESSAGE};

    const ERROR_FILE_NOT_FOUND: u32 = 2;
    const ERROR_PIPE_BUSY: u32 = 231;
    const ERROR_MORE_DATA: u32 = 234;

    #[derive(Debug)]
    pub enum ClientError { NotRunning, Io(u32), Bad(String) }
    impl std::fmt::Display for ClientError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                ClientError::NotRunning => write!(f, "Sortwyn index service is not running"),
                ClientError::Io(e) => write!(f, "pipe error {e}"),
                ClientError::Bad(s) => write!(f, "{s}"),
            }
        }
    }

    /// One request, one reply. Opens a connection per call (cheap, ~0.1 ms locally).
    pub fn call(req: &Request) -> Result<Reply, ClientError> {
        let name: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut h = INVALID_HANDLE_VALUE;
            for _ in 0..3 {
                h = CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, 0, null_mut());
                if h != INVALID_HANDLE_VALUE { break; }
                match GetLastError() {
                    ERROR_PIPE_BUSY => { WaitNamedPipeW(name.as_ptr(), 500); }
                    ERROR_FILE_NOT_FOUND => return Err(ClientError::NotRunning),
                    e => return Err(ClientError::Io(e)),
                }
            }
            if h == INVALID_HANDLE_VALUE { return Err(ClientError::Io(ERROR_PIPE_BUSY)); }
            let mut mode = PIPE_READMODE_MESSAGE;
            SetNamedPipeHandleState(h, &mut mode, null(), null());
            let body = serde_json::to_vec(req).map_err(|e| ClientError::Bad(e.to_string()))?;
            let mut wr = 0u32;
            if WriteFile(h, body.as_ptr(), body.len() as u32, &mut wr, null_mut()) == 0 {
                let e = GetLastError();
                CloseHandle(h);
                return Err(ClientError::Io(e));
            }
            let mut out: Vec<u8> = Vec::new();
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                let mut got = 0u32;
                let ok = ReadFile(h, chunk.as_mut_ptr(), chunk.len() as u32, &mut got, null_mut());
                out.extend_from_slice(&chunk[..got as usize]);
                if ok != 0 { break; }
                let e = GetLastError();
                if e != ERROR_MORE_DATA || out.len() > MAX_MSG { CloseHandle(h); return Err(ClientError::Io(e)); }
            }
            CloseHandle(h);
            serde_json::from_slice(&out).map_err(|e| ClientError::Bad(format!("bad reply: {e}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_json_shape_and_defaults() {
        let r: Request = serde_json::from_str(r#"{"op":"search","q":"invoice"}"#).unwrap();
        assert_eq!(r, Request::Search { q: "invoice".into(), limit: 50, sort: Sort::Name, desc: false, hidden: true });
        let s = serde_json::to_string(&Request::Status).unwrap();
        assert_eq!(s, r#"{"op":"status"}"#);
        assert!(serde_json::from_str::<Request>(r#"{"op":"delete","path":"C:\\x"}"#).is_err(), "no write ops exist");
    }
}
