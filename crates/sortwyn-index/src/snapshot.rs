//! Index snapshot on disk, so a restart is instant. Plain little-endian columns.
//! Every load is validated (offsets, char boundaries, parent rows): a damaged file is rejected,
//! never trusted — the caller then rebuilds from the source.
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use crate::index::{Index, VolumeInfo, NO_PARENT};

/// v2 adds the key column (needed to apply live changes). Older snapshots are rejected -> rebuild.
const MAGIC: &[u8; 8] = b"SWIX0002";
const END: &[u8; 4] = b"END!";

fn bad(m: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, m.to_string()) }

fn w_str(w: &mut impl Write, s: &str) -> io::Result<()> {
    w.write_all(&(s.len() as u64).to_le_bytes())?;
    w.write_all(s.as_bytes())
}

macro_rules! w_vec {
    ($w:expr, $v:expr) => {{
        $w.write_all(&($v.len() as u64).to_le_bytes())?;
        for x in $v.iter() { $w.write_all(&x.to_le_bytes())?; }
    }};
}

pub fn save(idx: &Index, path: &Path) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut w = BufWriter::with_capacity(1 << 20, File::create(&tmp)?);
        w.write_all(MAGIC)?;
        w.write_all(&(idx.vols.len() as u32).to_le_bytes())?;
        for v in &idx.vols {
            w_str(&mut w, &v.root)?;
            w_str(&mut w, &v.label)?;
            w_str(&mut w, &v.fs)?;
            w.write_all(&v.serial.to_le_bytes())?;
            w.write_all(&v.usn_journal_id.to_le_bytes())?;
            w.write_all(&v.next_usn.to_le_bytes())?;
        }
        w_str(&mut w, &idx.names)?;
        w_str(&mut w, &idx.lower)?;
        w_vec!(w, idx.name_off);
        w_vec!(w, idx.name_len);
        w_vec!(w, idx.lower_off);
        w_vec!(w, idx.lower_len);
        w_vec!(w, idx.parent);
        w_vec!(w, idx.size);
        w_vec!(w, idx.mtime);
        w_vec!(w, idx.flags);
        w_vec!(w, idx.vol);
        w_vec!(w, idx.key);
        w.write_all(END)?;
        w.flush()?;
        w.get_ref().sync_all()?;
    }
    std::fs::rename(&tmp, path) // replaces atomically: a crash mid-save never leaves a half file
}

struct R<T: Read>(T);
impl<T: Read> R<T> {
    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0u8; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn u32(&mut self) -> io::Result<u32> { Ok(u32::from_le_bytes(self.bytes()?)) }
    fn u64(&mut self) -> io::Result<u64> { Ok(u64::from_le_bytes(self.bytes()?)) }
    fn i64(&mut self) -> io::Result<i64> { Ok(i64::from_le_bytes(self.bytes()?)) }
    fn len(&mut self, max: u64) -> io::Result<usize> {
        let n = self.u64()?;
        if n > max { Err(bad("length too large")) } else { Ok(n as usize) }
    }
    fn string(&mut self, max: u64) -> io::Result<String> {
        let n = self.len(max)?;
        let mut b = vec![0u8; n];
        self.0.read_exact(&mut b)?;
        String::from_utf8(b).map_err(|_| bad("not utf-8"))
    }
}

macro_rules! r_vec {
    ($r:expr, $t:ty, $max:expr) => {{
        let n = $r.len($max)?;
        let sz = std::mem::size_of::<$t>();
        let mut raw = vec![0u8; n * sz];
        $r.0.read_exact(&mut raw)?;
        raw.chunks_exact(sz).map(|c| <$t>::from_le_bytes(c.try_into().unwrap())).collect::<Vec<$t>>()
    }};
}

pub fn load(path: &Path) -> io::Result<Index> {
    let mut r = R(BufReader::with_capacity(1 << 20, File::open(path)?));
    if &r.bytes::<8>()? != MAGIC { return Err(bad("not a Sortwyn snapshot")); }
    let nv = r.u32()?;
    if nv > 255 { return Err(bad("too many volumes")); }
    let mut vols = vec![];
    for _ in 0..nv {
        let root = r.string(4096)?;
        let label = r.string(4096)?;
        let fs = r.string(64)?;
        let serial = r.u32()?;
        let usn_journal_id = r.u64()?;
        let next_usn = r.i64()?;
        vols.push(VolumeInfo { root, label, fs, serial, usn_journal_id, next_usn });
    }
    const MAXB: u64 = 1 << 33;
    const MAXR: u64 = 1 << 31;
    let names = r.string(MAXB)?;
    let lower = r.string(MAXB)?;
    let mut idx = Index {
        vols,
        names,
        lower,
        name_off: r_vec!(r, u32, MAXR),
        name_len: r_vec!(r, u16, MAXR),
        lower_off: r_vec!(r, u32, MAXR),
        lower_len: r_vec!(r, u16, MAXR),
        parent: r_vec!(r, u32, MAXR),
        size: r_vec!(r, u64, MAXR),
        mtime: r_vec!(r, i64, MAXR),
        flags: r_vec!(r, u8, MAXR),
        vol: r_vec!(r, u8, MAXR),
        key: r_vec!(r, u64, MAXR),
        ..Default::default()
    };
    if &r.bytes::<4>()? != END { return Err(bad("truncated snapshot")); }
    validate(&idx)?;
    idx.deleted = idx.flags.iter().filter(|f| **f & crate::index::FLAG_DELETED != 0).count();
    Ok(idx)
}

fn validate(i: &Index) -> io::Result<()> {
    let n = i.parent.len();
    for len in [i.name_off.len(), i.name_len.len(), i.lower_off.len(), i.lower_len.len(), i.size.len(), i.mtime.len(), i.flags.len(), i.vol.len(), i.key.len()] {
        if len != n { return Err(bad("column lengths differ")); }
    }
    let ok = |s: &str, off: u32, len: u16| {
        let (a, b) = (off as usize, off as usize + len as usize);
        b <= s.len() && s.is_char_boundary(a) && s.is_char_boundary(b)
    };
    for r in 0..n {
        if !ok(&i.names, i.name_off[r], i.name_len[r]) || !ok(&i.lower, i.lower_off[r], i.lower_len[r]) {
            return Err(bad("name out of range"));
        }
        let p = i.parent[r];
        if p != NO_PARENT && (p as usize >= n || p as usize == r) { return Err(bad("bad parent row")); }
        if i.vol[r] as usize >= i.vols.len() { return Err(bad("bad volume")); }
    }
    Ok(())
}
