//! Look-alike photos (plan §16): a 64-bit difference hash of each picture, decoded and scaled by
//! Windows' own imaging (Windows.Graphics.Imaging, no extra codecs shipped). Pictures whose hashes
//! differ in at most `MAX_DIST` bits are the same shot: resized, re-saved, sent over WhatsApp,
//! lightly edited. Exact copies are found by `organize::dupes`; this finds the rest.
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use windows::core::HSTRING;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::{FileAccessMode, StorageFile};

/// 64-bit hashes this close are the same picture.
pub const MAX_DIST: u32 = 5;
/// Pictures with fewer light/dark changes than this (a small drawing on a white page, a flat
/// colour) all look alike to a 64-bit hash, so they are never matched.
const MIN_DETAIL: u32 = 12;
const EXTS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "bmp", "heic", "gif"];

#[derive(Debug, Clone, Copy)]
pub struct Print { pub hash: u64, pub vhash: u64, pub w: u32, pub h: u32 }

impl Print {
    pub fn detailed(&self) -> bool { self.hash.count_ones() + self.vhash.count_ones() >= MIN_DETAIL }
    /// Same picture: both fingerprints close and the same shape (a crop or a portrait/landscape
    /// pair is not "the same photo").
    pub fn same_as(&self, o: &Print) -> bool {
        let ar = |p: &Print| p.w as f64 / p.h.max(1) as f64;
        self.detailed() && o.detailed() && (ar(self) / ar(o) - 1.0).abs() < 0.08
            && distance(self.hash, o.hash) <= MAX_DIST && distance(self.vhash, o.vhash) <= MAX_DIST
    }
}

/// dHash: picture scaled to 9×9 grey; one 64-bit print compares each pixel with its right
/// neighbour, the other with the one below.
pub fn fingerprint(path: &Path) -> Option<Print> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str())).ok()?.get().ok()?;
    let stream = file.OpenAsync(FileAccessMode::Read).ok()?.get().ok()?;
    let dec = BitmapDecoder::CreateAsync(&stream).ok()?.get().ok()?;
    let (w, h) = (dec.OrientedPixelWidth().ok()?, dec.OrientedPixelHeight().ok()?);
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(9).ok()?;
    t.SetScaledHeight(9).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    let px = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, &t, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage).ok()?.get().ok()?;
    let data = px.DetachPixelData().ok()?;
    if data.len() < 9 * 9 * 4 { return None; }
    let grey = |x: usize, y: usize| { let i = (y * 9 + x) * 4; data[i] as u32 * 114 + data[i + 1] as u32 * 587 + data[i + 2] as u32 * 299 };
    let mut hash = 0u64;
    let mut vhash = 0u64;
    for y in 0..8 { for x in 0..8 {
        hash = (hash << 1) | (grey(x, y) > grey(x + 1, y)) as u64;
        vhash = (vhash << 1) | (grey(x, y) > grey(x, y + 1)) as u64;
    } }
    Some(Print { hash, vhash, w, h })
}

pub fn distance(a: u64, b: u64) -> u32 { (a ^ b).count_ones() }

/// A small JPEG of the picture (longest side `max` px) for showing in the app.
pub fn thumbnail(path: &Path, max: u32) -> Option<Vec<u8>> {
    use windows::Graphics::Imaging::BitmapEncoder;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str())).ok()?.get().ok()?;
    let stream = file.OpenAsync(FileAccessMode::Read).ok()?.get().ok()?;
    let dec = BitmapDecoder::CreateAsync(&stream).ok()?.get().ok()?;
    let (w, h) = (dec.OrientedPixelWidth().ok()?.max(1), dec.OrientedPixelHeight().ok()?.max(1));
    let s = (max as f64 / w.max(h) as f64).min(1.0);
    let (tw, th) = (((w as f64 * s) as u32).max(1), ((h as f64 * s) as u32).max(1));
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(tw).ok()?;
    t.SetScaledHeight(th).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    let px = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, &t, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage).ok()?.get().ok()?;
    let data = px.DetachPixelData().ok()?;
    if data.len() < (tw * th * 4) as usize { return None; }
    let out = InMemoryRandomAccessStream::new().ok()?;
    let enc = BitmapEncoder::CreateAsync(BitmapEncoder::JpegEncoderId().ok()?, &out).ok()?.get().ok()?;
    enc.SetPixelData(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, tw, th, 96.0, 96.0, &data).ok()?;
    enc.FlushAsync().ok()?.get().ok()?;
    let size = out.Size().ok()? as u32;
    let input = out.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    reader.LoadAsync(size).ok()?.get().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

#[derive(Debug, Clone, Serialize)]
pub struct Photo { pub path: String, pub size: u64, pub w: u32, pub h: u32, pub mtime: i64, pub keep: bool }

#[derive(Debug, Clone, Serialize)]
pub struct Group { pub id: usize, pub photos: Vec<Photo> }

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report { pub groups: Vec<Group>, pub looked_at: usize, pub unreadable: usize, pub skipped_cloud: usize }

fn collect(dir: &Path, min: u64, out: &mut Vec<(PathBuf, u64, i64)>, cloud: &mut usize, depth: usize) {
    if depth > 30 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let a = md.file_attributes();
        if a & 0x406 != 0 { continue; } // hidden, system, reparse
        let p = e.path();
        if md.is_dir() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n == "node_modules" || n == ".git" || n.starts_with('.') || n == "appdata" { continue; }
            collect(&p, min, out, cloud, depth + 1);
        } else {
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !EXTS.contains(&ext.as_str()) || md.len() < min { continue; }
            if a & (0x1000 | 0x0040_0000 | 0x0004_0000) != 0 { *cloud += 1; continue; } // online-only: reading would download it
            let mt = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            out.push((p, md.len(), mt));
        }
    }
}

/// Groups look-alike pictures under `roots`. The copy to keep: most pixels, then the oldest (usually the original), then the biggest file.
pub fn find(roots: &[PathBuf], min_size: u64) -> Report {
    let mut files = vec![];
    let mut r = Report::default();
    for root in roots { collect(root, min_size, &mut files, &mut r.skipped_cloud, 0); }
    let mut seen = std::collections::HashSet::new();
    files.retain(|(p, _, _)| seen.insert(p.to_string_lossy().to_lowercase()));
    r.looked_at = files.len();
    // decode on a few threads (Windows imaging is thread-safe; each thread uses the shared MTA)
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    let chunk = files.len().div_ceil(threads).max(1);
    let prints: Vec<Option<Print>> = std::thread::scope(|s| {
        let hs: Vec<_> = files.chunks(chunk).map(|c| s.spawn(move || c.iter().map(|(p, _, _)| fingerprint(p)).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let items: Vec<(usize, Print)> = prints.iter().enumerate().filter_map(|(i, p)| p.map(|p| (i, p))).collect();
    r.unreadable = files.len() - items.len();
    // every member must match the set's first picture (no chains: A~B~C~… would pull in pictures
    // that look nothing like A). n² on 64-bit popcounts: well under a second for 20 000 photos.
    let mut taken = vec![false; items.len()];
    let mut groups: Vec<Vec<usize>> = vec![];
    for a in 0..items.len() {
        if taken[a] || !items[a].1.detailed() { continue; }
        let mut g = vec![a];
        for b in a + 1..items.len() {
            if !taken[b] && items[a].1.same_as(&items[b].1) { g.push(b); }
        }
        if g.len() > 1 { for &i in &g { taken[i] = true; } groups.push(g); }
    }
    let mut out: Vec<Group> = groups.into_iter().map(|g| {
        let mut photos: Vec<Photo> = g.iter().map(|&i| {
            let (fi, pr) = items[i];
            let (p, size, mt) = &files[fi];
            Photo { path: p.to_string_lossy().into(), size: *size, w: pr.w, h: pr.h, mtime: *mt, keep: false }
        }).collect();
        photos.sort_by(|a, b| (b.w as u64 * b.h as u64).cmp(&(a.w as u64 * a.h as u64)).then(a.mtime.cmp(&b.mtime)).then(b.size.cmp(&a.size)));
        photos[0].keep = true;
        Group { id: 0, photos }
    }).collect();
    out.sort_by(|a, b| b.photos.iter().skip(1).map(|p| p.size).sum::<u64>().cmp(&a.photos.iter().skip(1).map(|p| p.size).sum::<u64>()));
    for (i, g) in out.iter_mut().enumerate() { g.id = i; }
    r.groups = out;
    r
}
