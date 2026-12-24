//! Pulls plain text out of documents, all on this PC: PDF (text layer, or Windows OCR for scans),
//! Word / Excel / PowerPoint (Office Open XML), and plain-text formats. Never writes anything.
use std::io::Read;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// Text kept per document (enough for invoices, letters, statements; keeps the index small).
pub const MAX_CHARS: usize = 16_000;
/// Bigger files are skipped (large PDFs are books / scans of many pages: low value, slow).
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// A document that takes longer than this is given up on.
pub const TIMEOUT: Duration = Duration::from_secs(20);

pub const EXTS: &[&str] = &["pdf", "docx", "xlsx", "pptx", "txt", "md", "csv", "log", "json", "xml", "html", "htm", "rtf"];

pub fn supported(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| EXTS.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How { Text, Pdf, PdfOcr, Office }

/// Extracts text with a time limit. `None` = nothing usable (or too slow / unreadable).
pub fn extract(path: &Path) -> Option<(String, How)> {
    let p = path.to_path_buf();
    let (tx, rx) = mpsc::channel();
    // lazy: a parser stuck forever leaves its thread behind; the timeout keeps the indexer moving.
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(|| extract_now(&p)).ok().flatten();
        let _ = tx.send(r);
    });
    rx.recv_timeout(TIMEOUT).ok().flatten()
}

fn extract_now(path: &Path) -> Option<(String, How)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let r = match ext.as_str() {
        "pdf" => pdf(path),
        "docx" => office(path, |n| n == "word/document.xml", "p").map(|t| (t, How::Office)),
        "xlsx" => office(path, |n| n == "xl/sharedStrings.xml", "si").map(|t| (t, How::Office)),
        "pptx" => office(path, |n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"), "p").map(|t| (t, How::Office)),
        "html" | "htm" | "xml" => plain(path).map(|t| (strip_tags(&t), How::Text)),
        _ => plain(path).map(|t| (t, How::Text)),
    }?;
    let t = tidy(&r.0);
    (t.chars().filter(|c| c.is_alphanumeric()).count() >= 3).then_some((t, r.1))
}

/// Collapses whitespace and cuts to MAX_CHARS.
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_CHARS * 2));
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() || c.is_control() {
            if !space && !out.is_empty() { out.push(' '); }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
        if out.len() >= MAX_CHARS * 2 { break; }
    }
    out.chars().take(MAX_CHARS).collect()
}

fn plain(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 256 * 1024];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    if buf.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = buf[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if buf.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = buf[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    // binary file wearing a text extension: skip
    if buf.iter().take(4096).filter(|b| **b == 0).count() > 8 { return None; }
    Some(String::from_utf8_lossy(buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&buf)).into_owned())
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => { inside = true; out.push(' '); }
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// Text nodes of the matching XML parts of an Office Open XML file, with a space after each
/// `brk` element (paragraph / shared string).
fn office(path: &Path, want: impl Fn(&str) -> bool, brk: &str) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    let mut z = zip::ZipArchive::new(f).ok()?;
    let mut names: Vec<String> = z.file_names().filter(|n| want(n)).map(|s| s.to_string()).collect();
    names.sort_by_key(|n| (n.len(), n.clone())); // slide2 before slide10
    let mut out = String::new();
    for n in names {
        let mut part = z.by_name(&n).ok()?;
        if part.size() > 64 * 1024 * 1024 { continue; } // zip bomb guard
        let mut xml = String::new();
        part.by_ref().take(64 * 1024 * 1024).read_to_string(&mut xml).ok()?;
        let mut r = quick_xml::Reader::from_str(&xml);
        loop {
            match r.read_event() {
                Ok(quick_xml::events::Event::Text(t)) => {
                    if let Ok(s) = t.unescape() { out.push_str(&s); }
                }
                Ok(quick_xml::events::Event::End(e)) => {
                    let name = e.local_name();
                    if name.as_ref() == brk.as_bytes() { out.push(' '); }
                }
                Ok(quick_xml::events::Event::Eof) => break,
                Err(_) => break,
                _ => {}
            }
            if out.len() > MAX_CHARS * 2 { return Some(out); }
        }
    }
    Some(out)
}

fn pdf(path: &Path) -> Option<(String, How)> {
    let bytes = std::fs::read(path).ok()?;
    let text = pdf_extract::extract_text_from_mem(&bytes).unwrap_or_default();
    if text.chars().filter(|c| c.is_alphanumeric()).count() >= 30 {
        return Some((text, How::Pdf));
    }
    // no text layer: a scan or a photo saved as PDF -> Windows OCR on the first pages
    ocr::pdf_pages(path, 3).map(|t| (t, How::PdfOcr))
}

pub mod ocr {
    //! Windows' built-in OCR (Windows.Media.Ocr) on PDF pages rendered by Windows.Data.Pdf.
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::InMemoryRandomAccessStream;
    use windows::Storage::StorageFile;

    pub fn pdf_pages(path: &Path, max_pages: u32) -> Option<String> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str())).ok()?.get().ok()?;
        let doc = PdfDocument::LoadFromFileAsync(&file).ok()?.get().ok()?;
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
        let limit = OcrEngine::MaxImageDimension().unwrap_or(4096);
        let mut out = String::new();
        for i in 0..doc.PageCount().ok()?.min(max_pages) {
            let page = doc.GetPage(i).ok()?;
            let size = page.Size().ok()?;
            // ~200 dpi equivalent width, within the OCR engine's limit
            let w = ((size.Width / 96.0 * 200.0) as u32).clamp(800, limit);
            let opts = PdfPageRenderOptions::new().ok()?;
            opts.SetDestinationWidth(w).ok()?;
            let stream = InMemoryRandomAccessStream::new().ok()?;
            page.RenderWithOptionsToStreamAsync(&stream, &opts).ok()?.get().ok()?;
            let dec = BitmapDecoder::CreateAsync(&stream).ok()?.get().ok()?;
            let bmp = dec.GetSoftwareBitmapAsync().ok()?.get().ok()?;
            let res = engine.RecognizeAsync(&bmp).ok()?.get().ok()?;
            out.push_str(&res.Text().ok()?.to_string_lossy());
            out.push(' ');
        }
        Some(out)
    }
}
