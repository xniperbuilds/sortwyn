//! "Found inside": an index of the words inside the user's documents, so `northwind` finds `1.pdf`
//! when NORTHWIND is written in it. Runs as the user, on the user's own folders, all on this PC.
pub mod extract;
pub mod similar;

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub struct Doc {
    pub path: String,
    pub size: u64,
    /// FILETIME of last write (what the index uses everywhere).
    pub mtime: i64,
    pub text: String,
}

/// A search hit inside a document.
#[derive(Debug, Clone)]
pub struct Hit { pub doc: u32, pub snippet: String }

#[derive(Default)]
pub struct ContentIndex {
    pub docs: Vec<Doc>,
    words: BTreeMap<String, Vec<u32>>,
}

#[derive(Debug, Default, Clone)]
pub struct RefreshStats { pub files_seen: usize, pub extracted: usize, pub reused: usize, pub removed: usize, pub failed: usize, pub ocr: usize }

// placeholder / cloud-only files: opening them downloads them (plan §5.5) -> skip
const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x4_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
const SKIP_DIRS: &[&str] = &["node_modules", ".git", "appdata", "$recycle.bin", "target", ".venv", "__pycache__"];

/// Lowercase words of at least 2 letters/digits (works for Urdu and any script).
pub fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 2).map(|w| w.to_lowercase())
}

impl ContentIndex {
    pub fn len(&self) -> usize { self.docs.len() }
    pub fn is_empty(&self) -> bool { self.docs.is_empty() }

    fn rebuild_words(&mut self) {
        let mut m: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for (i, d) in self.docs.iter().enumerate() {
            let mut seen: Vec<String> = words(&d.text).collect();
            seen.sort_unstable();
            seen.dedup();
            for w in seen { m.entry(w).or_default().push(i as u32); }
        }
        self.words = m;
    }

    /// Documents containing every term (a term matches any word that starts with it).
    pub fn search(&self, terms: &[String], limit: usize) -> Vec<Hit> {
        let terms: Vec<String> = terms.iter().flat_map(|t| words(t).collect::<Vec<_>>()).collect();
        if terms.is_empty() { return vec![]; }
        let mut result: Option<Vec<u32>> = None;
        for t in &terms {
            let mut docs: Vec<u32> = self.words.range(t.clone()..).take_while(|(w, _)| w.starts_with(t.as_str()))
                .flat_map(|(_, d)| d.iter().copied()).collect();
            docs.sort_unstable();
            docs.dedup();
            result = Some(match result {
                None => docs,
                Some(prev) => prev.into_iter().filter(|d| docs.binary_search(d).is_ok()).collect(),
            });
            if result.as_ref().is_some_and(|r| r.is_empty()) { return vec![]; }
        }
        result.unwrap_or_default().into_iter().take(limit)
            .map(|d| Hit { doc: d, snippet: snippet(&self.docs[d as usize].text, &terms[0]) })
            .collect()
    }

    /// Walks `roots`, re-reads only new or changed documents, drops vanished ones.
    pub fn refresh(&mut self, roots: &[PathBuf], progress: impl FnMut(&RefreshStats)) -> RefreshStats {
        self.refresh_with_checkpoints(roots, progress, |_| {})
    }

    /// Same, and every 50 newly read documents hands a usable index (everything known so far) to
    /// `checkpoint`, so a long first pass is searchable and survives the app being closed.
    pub fn refresh_with_checkpoints(&mut self, roots: &[PathBuf], mut progress: impl FnMut(&RefreshStats), mut checkpoint: impl FnMut(ContentIndex)) -> RefreshStats {
        let mut st = RefreshStats::default();
        let mut old: HashMap<String, Doc> = std::mem::take(&mut self.docs).into_iter().map(|d| (d.path.to_lowercase(), d)).collect();
        let mut out: Vec<Doc> = vec![];
        let mut stack: Vec<PathBuf> = roots.to_vec();
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                let a = md.file_attributes();
                if a & (ATTR_HIDDEN | ATTR_SYSTEM | ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS) != 0 { continue; }
                let p = e.path();
                if a & ATTR_DIRECTORY != 0 {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if a & ATTR_REPARSE == 0 && !SKIP_DIRS.contains(&n.as_str()) { stack.push(p); }
                    continue;
                }
                if !extract::supported(&p) || md.file_size() > extract::MAX_BYTES || md.file_size() == 0 { continue; }
                st.files_seen += 1;
                let key = p.to_string_lossy().to_string();
                let (size, mtime) = (md.file_size(), md.last_write_time() as i64);
                match old.remove(&key.to_lowercase()) {
                    Some(d) if d.size == size && d.mtime == mtime => { st.reused += 1; out.push(d); }
                    _ => match extract::extract(&p) {
                        Some((text, how)) => {
                            st.extracted += 1;
                            if how == extract::How::PdfOcr { st.ocr += 1; }
                            out.push(Doc { path: key, size, mtime, text });
                            if st.extracted % 50 == 0 {
                                let clone = |d: &Doc| Doc { path: d.path.clone(), size: d.size, mtime: d.mtime, text: d.text.clone() };
                                let mut part = ContentIndex { docs: out.iter().chain(old.values()).map(clone).collect(), words: BTreeMap::new() };
                                part.rebuild_words();
                                checkpoint(part);
                            }
                        }
                        None => st.failed += 1,
                    },
                }
                if st.files_seen % 25 == 0 { progress(&st); }
            }
        }
        st.removed = old.len();
        self.docs = out;
        self.rebuild_words();
        progress(&st);
        st
    }

    // ---------- disk ----------
    const MAGIC: &'static [u8; 8] = b"SWCT0001";

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        {
            let mut w = BufWriter::new(File::create(&tmp)?);
            w.write_all(Self::MAGIC)?;
            w.write_all(&(self.docs.len() as u64).to_le_bytes())?;
            for d in &self.docs {
                for s in [&d.path, &d.text] {
                    w.write_all(&(s.len() as u32).to_le_bytes())?;
                    w.write_all(s.as_bytes())?;
                }
                w.write_all(&d.size.to_le_bytes())?;
                w.write_all(&d.mtime.to_le_bytes())?;
            }
            w.flush()?;
        }
        std::fs::rename(tmp, path)
    }

    /// Damaged or foreign file -> error (caller rebuilds), never a half-loaded index.
    pub fn load(path: &Path) -> io::Result<ContentIndex> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let mut r = BufReader::new(File::open(path)?);
        let mut magic = [0u8; 8];
        r.read_exact(&mut magic)?;
        if &magic != Self::MAGIC { return Err(bad("not a content index")); }
        let mut b8 = [0u8; 8];
        r.read_exact(&mut b8)?;
        let n = u64::from_le_bytes(b8);
        if n > 5_000_000 { return Err(bad("too many documents")); }
        let mut docs = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let mut s2 = [String::new(), String::new()];
            for (k, s) in s2.iter_mut().enumerate() {
                let mut b4 = [0u8; 4];
                r.read_exact(&mut b4)?;
                let len = u32::from_le_bytes(b4) as usize;
                if len > if k == 0 { 64 * 1024 } else { extract::MAX_CHARS * 4 } { return Err(bad("field too long")); }
                let mut v = vec![0u8; len];
                r.read_exact(&mut v)?;
                *s = String::from_utf8(v).map_err(|_| bad("not utf-8"))?;
            }
            r.read_exact(&mut b8)?;
            let size = u64::from_le_bytes(b8);
            r.read_exact(&mut b8)?;
            let mtime = i64::from_le_bytes(b8);
            let [path, text] = s2;
            docs.push(Doc { path, size, mtime, text });
        }
        let mut ci = ContentIndex { docs, words: BTreeMap::new() };
        ci.rebuild_words();
        Ok(ci)
    }
}

/// ~140 characters around the first place `term` appears (case-insensitive).
pub fn snippet(text: &str, term: &str) -> String {
    let lower = text.to_lowercase();
    // lowercase can change byte lengths; map via char positions to stay on boundaries
    let Some(byte_at) = lower.find(term) else { return text.chars().take(140).collect() };
    let char_at = lower[..byte_at].chars().count();
    let start = char_at.saturating_sub(60);
    let s: String = text.chars().skip(start).take(140).collect();
    format!("{}{}{}", if start > 0 { "…" } else { "" }, s.trim(), if text.chars().count() > start + 140 { "…" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(docs: &[(&str, &str)]) -> ContentIndex {
        let mut c = ContentIndex { docs: docs.iter().map(|(p, t)| Doc { path: p.to_string(), size: 1, mtime: 1, text: t.to_string() }).collect(), words: BTreeMap::new() };
        c.rebuild_words();
        c
    }

    #[test]
    fn finds_words_inside_with_prefix_and_all_terms() {
        let c = idx(&[
            ("C:\\a\\1.pdf", "Northwind Traders — Tax Invoice No. 4471, total Rs 12,500"),
            ("C:\\a\\2.pdf", "K-Electric bill for November"),
            ("C:\\a\\3.docx", "رسید بجلی نومبر — K-Electric"),
        ]);
        let p = |h: &Vec<Hit>| h.iter().map(|x| c.docs[x.doc as usize].path.clone()).collect::<Vec<_>>();
        assert_eq!(p(&c.search(&["northwind".into()], 10)), vec!["C:\\a\\1.pdf"]);
        assert_eq!(p(&c.search(&["invo".into()], 10)), vec!["C:\\a\\1.pdf"], "prefix match");
        assert_eq!(c.search(&["electric".into()], 10).len(), 2);
        assert_eq!(p(&c.search(&["electric".into(), "نومبر".into()], 10)), vec!["C:\\a\\3.docx"], "all terms + Urdu");
        assert!(c.search(&["nothinghere".into()], 10).is_empty());
        assert!(c.search(&[], 10).is_empty());
        let h = c.search(&["4471".into()], 1);
        assert!(h[0].snippet.contains("4471"));
    }

    #[test]
    fn snippet_handles_multibyte_and_edges() {
        let t = "ابتدا ".repeat(40) + "NORTHWIND invoice" + &" آخر".repeat(40);
        let s = snippet(&t, "northwind");
        assert!(s.contains("NORTHWIND") && s.starts_with('…') && s.ends_with('…'));
        assert_eq!(snippet("short northwind", "northwind"), "short northwind");
        assert_eq!(snippet("abc", "zzz"), "abc");
    }

    #[test]
    fn save_load_roundtrip_and_reject_damage() {
        let c = idx(&[("C:\\x\\1.pdf", "NORTHWIND invoice"), ("C:\\x\\ب.txt", "اردو متن")]);
        let p = std::env::temp_dir().join(format!("sw_content_{}.idx", std::process::id()));
        c.save(&p).unwrap();
        let back = ContentIndex::load(&p).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back.search(&["northwind".into()], 5).len(), 1);
        assert_eq!(back.search(&["اردو".into()], 5).len(), 1);
        let bytes = std::fs::read(&p).unwrap();
        std::fs::write(&p, &bytes[..bytes.len() - 5]).unwrap();
        assert!(ContentIndex::load(&p).is_err(), "truncated file must be rejected");
        let _ = std::fs::remove_file(&p);
    }
}
