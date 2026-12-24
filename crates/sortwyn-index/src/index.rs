//! Column store. One row per file or folder; rows reference their parent by row number.
//! Live changes (create / rename / move / delete / size) are applied in place: renamed names are
//! appended to the name buffers and deleted rows become tombstones; `compact` reclaims both.
use std::collections::HashMap;

pub const FLAG_DIR: u8 = 1;
pub const FLAG_HIDDEN: u8 = 2;
pub const FLAG_SYSTEM: u8 = 4;
/// The name could not be decoded losslessly (unpaired UTF-16 surrogate). Shown with U+FFFD.
pub const FLAG_LOSSY: u8 = 8;
/// Row was deleted on disk; kept until the next compaction so row numbers stay stable.
pub const FLAG_DELETED: u8 = 16;
pub const NO_PARENT: u32 = u32::MAX;
const NO_ROW: u32 = u32::MAX;

/// NTFS file references carry a 16-bit sequence number on top; the record number is the rest.
#[inline]
fn record_no(key: u64) -> usize { (key & 0x0000_FFFF_FFFF_FFFF) as usize }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeInfo {
    /// Root as shown to the user, e.g. `C:\` or `D:\Photos` for a walked folder.
    pub root: String,
    pub serial: u32,
    pub label: String,
    pub fs: String,
    /// USN journal id + next usn the index is current up to (NTFS only, 0 otherwise).
    pub usn_journal_id: u64,
    pub next_usn: i64,
}

/// A change to apply to a live index. Keys are NTFS file references (or walk keys).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Created, renamed or moved: the row for `key` ends up with this name, parent and kind.
    Upsert { vol: u8, key: u64, parent_key: u64, name: String, flags: u8 },
    /// Size / time / attribute refresh for an existing row.
    Meta { vol: u8, key: u64, size: u64, mtime: i64, flags: u8 },
    Delete { vol: u8, key: u64 },
}

/// Struct-of-arrays index. Names are stored twice: original case for display, lowercase for
/// matching (matching never allocates).
#[derive(Default)]
pub struct Index {
    pub(crate) vols: Vec<VolumeInfo>,
    pub(crate) names: String,
    pub(crate) name_off: Vec<u32>,
    pub(crate) name_len: Vec<u16>,
    pub(crate) lower: String,
    pub(crate) lower_off: Vec<u32>,
    pub(crate) lower_len: Vec<u16>,
    pub(crate) parent: Vec<u32>,
    pub(crate) size: Vec<u64>,
    /// Last write time as FILETIME (100 ns ticks since 1601-01-01 UTC). 0 = unknown.
    pub(crate) mtime: Vec<i64>,
    pub(crate) flags: Vec<u8>,
    pub(crate) vol: Vec<u8>,
    /// Source key of each row (NTFS file reference, or walk counter).
    pub(crate) key: Vec<u64>,
    /// Per volume: record number -> row. Built on first live change; not saved.
    pub(crate) lookup: Vec<Vec<u32>>,
    /// Name-buffer bytes no longer referenced (after renames / deletes).
    pub(crate) dead_bytes: usize,
    pub(crate) deleted: usize,
}

/// One row, borrowed.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    pub row: u32,
    pub name: &'a str,
    pub size: u64,
    pub mtime: i64,
    pub flags: u8,
    pub vol: u8,
}

impl Entry<'_> {
    pub fn is_dir(&self) -> bool { self.flags & FLAG_DIR != 0 }
}

impl Index {
    /// Rows including tombstones (row numbers run 0..len()).
    pub fn len(&self) -> usize { self.parent.len() }
    /// Rows that exist on disk.
    pub fn live_len(&self) -> usize { self.parent.len() - self.deleted }
    pub fn is_empty(&self) -> bool { self.live_len() == 0 }
    pub fn volumes(&self) -> &[VolumeInfo] { &self.vols }
    pub fn volume_mut(&mut self, v: u8) -> Option<&mut VolumeInfo> { self.vols.get_mut(v as usize) }
    pub fn is_deleted(&self, row: u32) -> bool { self.flags[row as usize] & FLAG_DELETED != 0 }

    pub fn entry(&self, row: u32) -> Entry<'_> {
        let r = row as usize;
        Entry { row, name: self.name(r), size: self.size[r], mtime: self.mtime[r], flags: self.flags[r], vol: self.vol[r] }
    }

    #[inline]
    pub(crate) fn name(&self, r: usize) -> &str {
        let s = self.name_off[r] as usize;
        &self.names[s..s + self.name_len[r] as usize]
    }

    #[inline]
    pub(crate) fn lower(&self, r: usize) -> &str {
        let s = self.lower_off[r] as usize;
        &self.lower[s..s + self.lower_len[r] as usize]
    }

    pub fn parent_of(&self, row: u32) -> Option<u32> {
        let p = self.parent[row as usize];
        (p != NO_PARENT).then_some(p)
    }

    /// Full path, built from the parent chain. Guarded against cycles in damaged data.
    pub fn path(&self, row: u32) -> String {
        let mut parts: Vec<&str> = vec![self.name(row as usize)];
        let mut p = self.parent[row as usize];
        let mut guard = 0;
        while p != NO_PARENT && guard < 512 {
            parts.push(self.name(p as usize));
            p = self.parent[p as usize];
            guard += 1;
        }
        let root = self.vols.get(self.vol[row as usize] as usize).map(|v| v.root.as_str()).unwrap_or("");
        let mut out = String::with_capacity(root.len() + parts.iter().map(|s| s.len() + 1).sum::<usize>());
        out.push_str(root);
        for (i, part) in parts.iter().rev().enumerate() {
            if i > 0 || !(out.ends_with('\\') || out.is_empty()) { out.push('\\'); }
            out.push_str(part);
        }
        out
    }

    /// Folder that holds `row` (its parent's path, or the volume root).
    pub fn folder(&self, row: u32) -> String {
        match self.parent_of(row) {
            Some(p) => self.path(p),
            None => self.vols.get(self.vol[row as usize] as usize).map(|v| v.root.clone()).unwrap_or_default(),
        }
    }

    /// Bytes held by the columns (what the index costs in RAM, roughly).
    pub fn memory_bytes(&self) -> usize {
        self.names.capacity() + self.lower.capacity()
            + self.name_off.capacity() * 4 + self.name_len.capacity() * 2
            + self.lower_off.capacity() * 4 + self.lower_len.capacity() * 2
            + self.parent.capacity() * 4 + self.size.capacity() * 8 + self.mtime.capacity() * 8
            + self.flags.capacity() + self.vol.capacity() + self.key.capacity() * 8
            + self.lookup.iter().map(|l| l.capacity() * 4).sum::<usize>()
    }

    /// Share of the name buffers that is garbage (0.0 – 1.0).
    pub fn garbage_ratio(&self) -> f64 {
        let total = self.names.len() + self.lower.len();
        if total == 0 { 0.0 } else { self.dead_bytes as f64 / total as f64 }
    }

    /// Adds every row of `other` (another volume) to this index.
    pub fn merge(&mut self, other: Index) {
        let vol_base = self.vols.len() as u8;
        let row_base = self.len() as u32;
        let names_base = self.names.len() as u32;
        let lower_base = self.lower.len() as u32;
        self.vols.extend(other.vols);
        self.names.push_str(&other.names);
        self.lower.push_str(&other.lower);
        self.name_off.extend(other.name_off.iter().map(|o| o + names_base));
        self.lower_off.extend(other.lower_off.iter().map(|o| o + lower_base));
        self.name_len.extend(other.name_len);
        self.lower_len.extend(other.lower_len);
        self.parent.extend(other.parent.iter().map(|p| if *p == NO_PARENT { NO_PARENT } else { p + row_base }));
        self.size.extend(other.size);
        self.mtime.extend(other.mtime);
        self.flags.extend(other.flags);
        self.vol.extend(other.vol.iter().map(|v| v + vol_base));
        self.key.extend(other.key);
        self.dead_bytes += other.dead_bytes;
        self.deleted += other.deleted;
        self.lookup.clear();
    }

    // ---------- live changes ----------

    fn ensure_lookup(&mut self) {
        if self.lookup.len() == self.vols.len() { return; }
        let mut lk: Vec<Vec<u32>> = vec![Vec::new(); self.vols.len()];
        for r in 0..self.len() {
            if self.flags[r] & FLAG_DELETED != 0 { continue; }
            let t = &mut lk[self.vol[r] as usize];
            let n = record_no(self.key[r]);
            if n >= t.len() { t.resize(n + 1, NO_ROW); }
            t[n] = r as u32;
        }
        self.lookup = lk;
    }

    /// Live row for an exact key (record number AND sequence must match).
    pub fn find(&mut self, vol: u8, key: u64) -> Option<u32> {
        self.ensure_lookup();
        let row = *self.lookup.get(vol as usize)?.get(record_no(key))?;
        (row != NO_ROW && self.key[row as usize] == key && self.flags[row as usize] & FLAG_DELETED == 0).then_some(row)
    }

    /// Any live row in this record slot (the key may hold an older sequence number).
    fn slot(&mut self, vol: u8, key: u64) -> Option<u32> {
        self.ensure_lookup();
        let row = *self.lookup.get(vol as usize)?.get(record_no(key))?;
        (row != NO_ROW && self.flags[row as usize] & FLAG_DELETED == 0).then_some(row)
    }

    fn set_slot(&mut self, vol: u8, key: u64, row: u32) {
        self.ensure_lookup();
        let t = &mut self.lookup[vol as usize];
        let n = record_no(key);
        if n >= t.len() { t.resize(n + 1, NO_ROW); }
        t[n] = row;
    }

    fn write_name(&mut self, r: usize, name: &str) {
        let name = clamp_name(name);
        if self.name_len.len() > r {
            self.dead_bytes += self.name_len[r] as usize + self.lower_len[r] as usize;
            self.name_off[r] = self.names.len() as u32;
            self.name_len[r] = name.len() as u16;
        }
        self.names.push_str(name);
        let start = self.lower.len();
        for c in name.chars() { self.lower.extend(c.to_lowercase()); }
        let llen = (self.lower.len() - start).min(u16::MAX as usize);
        if self.lower_len.len() > r {
            self.lower_off[r] = start as u32;
            self.lower_len[r] = llen as u16;
        }
    }

    fn tombstone(&mut self, row: u32) {
        let r = row as usize;
        if self.flags[r] & FLAG_DELETED == 0 {
            self.flags[r] |= FLAG_DELETED;
            self.dead_bytes += self.name_len[r] as usize + self.lower_len[r] as usize;
            self.deleted += 1;
        }
    }

    /// Applies one change. Returns true if the index changed.
    pub fn apply(&mut self, c: &Change) -> bool {
        match c {
            Change::Delete { vol, key } => match self.find(*vol, *key) {
                Some(row) => { self.tombstone(row); self.set_slot(*vol, *key, NO_ROW); true }
                None => false,
            },
            Change::Meta { vol, key, size, mtime, flags } => match self.find(*vol, *key) {
                Some(row) => {
                    let r = row as usize;
                    let keep = self.flags[r] & (FLAG_DIR | FLAG_LOSSY);
                    let nf = keep | (flags & (FLAG_HIDDEN | FLAG_SYSTEM));
                    let changed = self.size[r] != *size || self.mtime[r] != *mtime || self.flags[r] != nf;
                    self.size[r] = if keep & FLAG_DIR != 0 { 0 } else { *size };
                    self.mtime[r] = *mtime;
                    self.flags[r] = nf;
                    changed
                }
                None => false,
            },
            Change::Upsert { vol, key, parent_key, name, flags } => {
                let parent = self.find(*vol, *parent_key).unwrap_or(NO_PARENT);
                // record reused with a new sequence number: the old file is gone
                if let Some(old) = self.slot(*vol, *key) {
                    if self.key[old as usize] != *key { self.tombstone(old); }
                }
                match self.find(*vol, *key) {
                    Some(row) => {
                        let r = row as usize;
                        let mut changed = false;
                        if self.name(r) != name.as_str() { self.write_name(r, name); changed = true; }
                        if self.parent[r] != parent && parent != row { self.parent[r] = parent; changed = true; }
                        let nf = (self.flags[r] & !(FLAG_HIDDEN | FLAG_SYSTEM | FLAG_LOSSY)) | (flags & (FLAG_HIDDEN | FLAG_SYSTEM | FLAG_LOSSY));
                        if nf != self.flags[r] { self.flags[r] = nf; changed = true; }
                        changed
                    }
                    None => {
                        let r = self.len();
                        self.name_off.push(self.names.len() as u32);
                        self.name_len.push(clamp_name(name).len() as u16);
                        self.lower_off.push(0);
                        self.lower_len.push(0);
                        // write_name fills the lower columns for row r (already pushed)
                        let start = self.lower.len();
                        let nm = clamp_name(name).to_string();
                        self.names.push_str(&nm);
                        for ch in nm.chars() { self.lower.extend(ch.to_lowercase()); }
                        self.lower_off[r] = start as u32;
                        self.lower_len[r] = (self.lower.len() - start).min(u16::MAX as usize) as u16;
                        self.parent.push(parent);
                        self.size.push(0);
                        self.mtime.push(0);
                        self.flags.push(flags & !FLAG_DELETED);
                        self.vol.push(*vol);
                        self.key.push(*key);
                        self.set_slot(*vol, *key, r as u32);
                        true
                    }
                }
            }
        }
    }

    /// Live children of a folder row (`None` = top level of the volume).
    /// lazy: linear scan — fine for walked volumes (USB, ~1e5 rows); NTFS volumes use the journal
    /// and never call this. Upgrade: a child list per folder if walked volumes grow large.
    pub fn children(&self, vol: u8, parent: Option<u32>) -> Vec<u32> {
        let p = parent.unwrap_or(NO_PARENT);
        (0..self.len() as u32)
            .filter(|&r| self.vol[r as usize] == vol && self.parent[r as usize] == p && self.flags[r as usize] & FLAG_DELETED == 0)
            .collect()
    }

    /// Source key of a row.
    pub fn key_of(&self, row: u32) -> u64 { self.key[row as usize] }

    /// A key not used yet on `vol` (walked volumes number their rows themselves).
    pub fn next_key(&self, vol: u8) -> u64 {
        (0..self.len()).filter(|&r| self.vol[r] == vol).map(|r| self.key[r]).max().unwrap_or(0) + 1
    }

    /// Row for a path inside a volume's root (`None` if not indexed). Matching is case-insensitive.
    pub fn row_by_path(&self, vol: u8, rel: &str) -> Option<Option<u32>> {
        let mut cur: Option<u32> = None;
        for part in rel.split(['\\', '/']).filter(|p| !p.is_empty()) {
            let want = part.to_lowercase();
            cur = Some(*self.children(vol, cur).iter().find(|&&r| self.lower(r as usize) == want)?);
        }
        Some(cur)
    }

    /// Deletes a row and everything under it.
    pub fn delete_tree(&mut self, vol: u8, row: u32) -> usize {
        let mut stack = vec![row];
        let mut n = 0;
        while let Some(r) = stack.pop() {
            stack.extend(self.children(vol, Some(r)));
            let key = self.key[r as usize];
            if self.apply(&Change::Delete { vol, key }) { n += 1; }
        }
        n
    }

    /// Rebuilds the columns without tombstones and dead name bytes. Row numbers change.
    pub fn compact(&mut self) {
        let n = self.len();
        let mut map = vec![NO_ROW; n];
        let mut next = 0u32;
        for r in 0..n {
            if self.flags[r] & FLAG_DELETED == 0 { map[r] = next; next += 1; }
        }
        let live = next as usize;
        let mut out = Index { vols: std::mem::take(&mut self.vols), ..Default::default() };
        out.names.reserve(self.names.len() - self.dead_bytes / 2);
        out.lower.reserve(self.lower.len() - self.dead_bytes / 2);
        for v in [&mut out.name_off, &mut out.lower_off, &mut out.parent] { v.reserve(live); }
        for r in 0..n {
            if map[r] == NO_ROW { continue; }
            out.name_off.push(out.names.len() as u32);
            out.name_len.push(self.name_len[r]);
            out.names.push_str(self.name(r));
            out.lower_off.push(out.lower.len() as u32);
            out.lower_len.push(self.lower_len[r]);
            out.lower.push_str(self.lower(r));
            let p = self.parent[r];
            out.parent.push(if p == NO_PARENT { NO_PARENT } else { map[p as usize] }); // deleted parent -> top level
            out.size.push(self.size[r]);
            out.mtime.push(self.mtime[r]);
            out.flags.push(self.flags[r]);
            out.vol.push(self.vol[r]);
            out.key.push(self.key[r]);
        }
        *self = out;
    }
}

fn clamp_name(name: &str) -> &str {
    if name.len() > u16::MAX as usize { &name[..floor_char(name, u16::MAX as usize)] } else { name }
}

/// Builds one volume's index. Rows arrive in any order with their own key and their parent's key
/// (NTFS file reference, or a walk counter); `finish` turns keys into row numbers.
pub struct IndexBuilder {
    idx: Index,
    parent_key: Vec<u64>,
}

impl IndexBuilder {
    pub fn new(vol: VolumeInfo) -> Self {
        let idx = Index { vols: vec![vol], ..Default::default() };
        IndexBuilder { idx, parent_key: vec![] }
    }

    pub fn with_capacity(vol: VolumeInfo, rows: usize, name_bytes: usize) -> Self {
        let mut b = Self::new(vol);
        let i = &mut b.idx;
        i.names.reserve(name_bytes);
        i.lower.reserve(name_bytes);
        for v in [&mut i.name_off, &mut i.lower_off, &mut i.parent] { v.reserve(rows); }
        i.key.reserve(rows);
        b.parent_key.reserve(rows);
        b
    }

    pub fn volume_mut(&mut self) -> &mut VolumeInfo { &mut self.idx.vols[0] }

    /// `flags` uses FLAG_*; `mtime` is a FILETIME (0 if unknown).
    pub fn push(&mut self, key: u64, parent_key: u64, name: &str, size: u64, mtime: i64, flags: u8) {
        let i = &mut self.idx;
        let name = clamp_name(name);
        i.name_off.push(i.names.len() as u32);
        i.name_len.push(name.len() as u16);
        i.names.push_str(name);
        let start = i.lower.len();
        for c in name.chars() { i.lower.extend(c.to_lowercase()); }
        let llen = (i.lower.len() - start).min(u16::MAX as usize);
        i.lower_off.push(start as u32);
        i.lower_len.push(llen as u16);
        i.parent.push(NO_PARENT);
        i.size.push(size);
        i.mtime.push(mtime);
        i.flags.push(flags);
        i.vol.push(0);
        i.key.push(key);
        self.parent_key.push(parent_key);
    }

    pub fn len(&self) -> usize { self.idx.key.len() }
    pub fn is_empty(&self) -> bool { self.idx.key.is_empty() }

    /// Resolves parents. A parent key that is not a row (the volume root, or a record we skipped)
    /// makes the row top-level.
    pub fn finish(mut self) -> Index {
        let map: HashMap<u64, u32> = self.idx.key.iter().enumerate().map(|(r, k)| (*k, r as u32)).collect();
        for (r, pk) in self.parent_key.iter().enumerate() {
            if let Some(&p) = map.get(pk) {
                if p as usize != r { self.idx.parent[r] = p; }
            }
        }
        self.idx
    }
}

fn floor_char(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) { i -= 1; }
    i
}
