//! NTFS source: reads the raw `$MFT` (ntfs-reader) — names, parents, sizes and times in one pass.
//! Needs an elevated process (it opens `\\.\C:` for reading). Read-only.
use std::ffi::OsStr;

use ntfs_reader::{MftScan, Volume};

use crate::index::{Index, IndexBuilder, VolumeInfo, FLAG_DIR, FLAG_HIDDEN, FLAG_LOSSY, FLAG_SYSTEM};

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;

#[derive(Debug)]
pub enum NtfsError {
    AccessDenied,
    Other(String),
}

impl std::fmt::Display for NtfsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NtfsError::AccessDenied => write!(f, "access denied: reading the MFT needs administrator rights"),
            NtfsError::Other(s) => write!(f, "{s}"),
        }
    }
}

fn err(e: ntfs_reader::NtfsReaderError) -> NtfsError {
    let s = format!("{e:?}");
    if s.contains("AccessDenied") { NtfsError::AccessDenied } else { NtfsError::Other(s) }
}

/// Indexes a whole NTFS volume, e.g. `index_volume('C')`.
pub fn index_volume(letter: char) -> Result<Index, NtfsError> {
    let letter = letter.to_ascii_uppercase();
    // Note the journal position BEFORE scanning: whatever changes during the scan is replayed
    // afterwards (applying a change twice is harmless).
    let (usn_journal_id, next_usn) = match crate::usn::Journal::open(letter, 0) {
        Ok(j) => (j.id, j.next_usn),
        Err(NtfsError::AccessDenied) => return Err(NtfsError::AccessDenied),
        Err(_) => (0, 0), // no active journal (some removable NTFS drives): index still works, rescans instead
    };
    let (label, serial, fs) = crate::usn::volume_info(letter).unwrap_or_default();
    let vol = Volume::new(format!(r"\\.\{letter}:")).map_err(err)?;
    let mut scan = MftScan::new(vol).map_err(err)?;
    let info = VolumeInfo {
        root: format!("{letter}:\\"),
        serial,
        label,
        fs: if fs.is_empty() { "NTFS".into() } else { fs },
        usn_journal_id,
        next_usn,
    };
    let mut b = IndexBuilder::with_capacity(info, 1 << 20, 48 << 20);
    while let Some(chunk) = scan.next_chunk().map_err(err)? {
        for f in chunk.files() {
            if f.is_extension() { continue; }
            let Some(nm) = f.best_name() else { continue };
            let os = nm.to_os_string();
            let (name, lossy) = name_of(&os);
            // NTFS metafiles ($MFT, $LogFile...) live in the root; hide them like Explorer does.
            if name.starts_with('$') && nm.parent_number() == 5 { continue; }
            let (mtime, attrs) = f.standard_information()
                .map(|si| (crate::time::from_unix_nanos(si.modified().unix_timestamp_nanos()), si.file_attributes()))
                .unwrap_or((0, 0));
            let is_dir = f.is_directory();
            let size = if is_dir { 0 } else { f.data_streams().find(|s| s.name.is_none()).map(|s| s.size).unwrap_or(0) };
            let mut flags = 0u8;
            if is_dir { flags |= FLAG_DIR; }
            if attrs & ATTR_HIDDEN != 0 { flags |= FLAG_HIDDEN; }
            if attrs & ATTR_SYSTEM != 0 { flags |= FLAG_SYSTEM; }
            if lossy { flags |= FLAG_LOSSY; }
            b.push(f.reference(), nm.parent_reference(), &name, size, mtime, flags);
        }
    }
    Ok(b.finish())
}

fn name_of(os: &OsStr) -> (String, bool) {
    match os.to_str() {
        Some(s) => (s.to_owned(), false),
        None => (os.to_string_lossy().into_owned(), true),
    }
}
