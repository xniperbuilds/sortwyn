//! Where should a file go? Name patterns first (whole words, only for the right kind of file —
//! "Billie Eilish.mp3" is not a bill), then the file's kind by extension. Unknown -> no answer:
//! Sortwyn never guesses with a file it does not understand.
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind { Image, Video, Audio, Document, Sheet, Slides, Ebook, Archive, Installer, Code, Font, Design, Torrent, Other }

pub fn kind_of(ext: &str) -> Kind {
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "bmp" | "tif" | "tiff" | "svg" | "raw" | "cr2" | "nef" | "arw" | "dng" => Kind::Image,
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "3gp" | "flv" => Kind::Video,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "wma" | "opus" | "amr" => Kind::Audio,
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" => Kind::Document,
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" => Kind::Sheet,
        "ppt" | "pptx" | "odp" | "key" => Kind::Slides,
        "epub" | "mobi" | "azw3" | "djvu" => Kind::Ebook,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" => Kind::Archive,
        "exe" | "msi" | "msix" | "appx" | "msixbundle" => Kind::Installer,
        "py" | "js" | "ts" | "rs" | "java" | "c" | "cpp" | "cs" | "go" | "php" | "sql" | "sh" | "ps1" | "bat" => Kind::Code,
        "ttf" | "otf" | "woff" | "woff2" => Kind::Font,
        "psd" | "ai" | "fig" | "xd" | "sketch" | "indd" | "cdr" => Kind::Design,
        "torrent" => Kind::Torrent,
        _ => Kind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    /// Relative to the organize root, e.g. `Pictures\Screenshots\2026-12`.
    pub folder: String,
    pub reason: String,
    /// 0..1. Auto mode acts only on >= 0.85 (plan §5.1); lower goes to Suggestions.
    pub confidence: f32,
    pub rule: &'static str,
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid pattern"))
}

/// Whole lowercase words of a file name (no extension), split on anything not a letter/digit.
fn words(stem: &str) -> Vec<String> {
    stem.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// A date written in the name (2026-12-22, 20261222, 22-12-2026) -> (year, month).
fn date_in_name(stem: &str) -> Option<(i32, u32)> {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(&A, r"(?:^|[^0-9])((?:19|20)\d{2})[-_.]?(0[1-9]|1[0-2])[-_.]?(0[1-9]|[12]\d|3[01])(?:[^0-9]|$)").captures(stem) {
        return Some((c[1].parse().ok()?, c[2].parse().ok()?));
    }
    if let Some(c) = re(&B, r"(?:^|[^0-9])(0[1-9]|[12]\d|3[01])[-_.](0[1-9]|1[0-2])[-_.]((?:19|20)\d{2})(?:[^0-9]|$)").captures(stem) {
        return Some((c[3].parse().ok()?, c[2].parse().ok()?));
    }
    None
}

/// Title-cases a show / movie name taken from dots and underscores ("the.big.bang" -> "The Big Bang").
fn title(s: &str) -> String {
    s.split(|c: char| c == '.' || c == '_' || c == ' ' || c == '-')
        .filter(|w| !w.is_empty())
        .map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Characters Windows does not allow in folder names (names come from file names, so rare).
fn safe(s: &str) -> String {
    let t: String = s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { ' ' } else { c }).collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() { "Unnamed".into() } else { t.chars().take(80).collect() }
}

/// `mtime_ym`: (year, month) of the file's last write, used when the name has no date.
pub fn classify(file_name: &str, mtime_ym: (i32, u32)) -> Option<Decision> {
    let (stem, ext) = match file_name.rfind('.') {
        Some(i) if i > 0 => (&file_name[..i], file_name[i + 1..].to_lowercase()),
        _ => (file_name, String::new()),
    };
    let kind = kind_of(&ext);
    let w = words(stem);
    let has = |list: &[&str]| w.iter().any(|x| list.contains(&x.as_str()));
    let (y, m) = date_in_name(stem).unwrap_or(mtime_ym);
    let d = |folder: String, reason: &str, confidence: f32, rule: &'static str| Some(Decision { folder, reason: reason.into(), confidence, rule });
    let low = stem.to_lowercase();

    static WA: OnceLock<Regex> = OnceLock::new();
    static CAM: OnceLock<Regex> = OnceLock::new();
    static EP: OnceLock<Regex> = OnceLock::new();
    static MOVIE: OnceLock<Regex> = OnceLock::new();
    static COURSE: OnceLock<Regex> = OnceLock::new();
    static ARTIST: OnceLock<Regex> = OnceLock::new();

    // ---- pictures ----
    if kind == Kind::Image || kind == Kind::Video {
        if low.starts_with("screenshot") || low.starts_with("screen shot") || has(&["screenshot", "screenshots", "snip", "capture"]) {
            let base = if kind == Kind::Image { "Pictures" } else { "Videos" };
            return d(format!("{base}\\Screenshots\\{y}-{m:02}"), "Screenshot in the name", 0.95, "screenshot");
        }
        if re(&WA, r"(?i)^(img|vid|aud|ptt)-\d{8}-wa\d+$").is_match(stem) || low.starts_with("whatsapp image") || low.starts_with("whatsapp video") {
            let base = if kind == Kind::Image { "Pictures" } else { "Videos" };
            return d(format!("{base}\\WhatsApp\\{y}"), "WhatsApp file name", 0.95, "whatsapp");
        }
        if re(&CAM, r"(?i)^(img|dsc|dscn|dscf|pxl|mvimg|vid|p)_?\d{4,}|^\d{8}_\d{6}").is_match(stem) {
            let base = if kind == Kind::Image { "Pictures" } else { "Videos" };
            return d(format!("{base}\\Camera\\{y}\\{m:02}"), "Camera / phone photo name", 0.9, "camera");
        }
    }
    // ---- shows and movies ----
    if kind == Kind::Video {
        if let Some(c) = re(&EP, r"(?i)^(.+?)[ ._\-]+s(\d{1,2})[ ._\-]?e\d{1,3}|^(.+?)[ ._\-]+(\d{1,2})x\d{2}(?:\D|$)").captures(stem) {
            let show = c.get(1).or(c.get(3)).map(|x| title(x.as_str())).unwrap_or_default();
            let season: u32 = c.get(2).or(c.get(4)).and_then(|x| x.as_str().parse().ok()).unwrap_or(1);
            if !show.is_empty() {
                return d(format!("Videos\\Shows\\{}\\Season {season}", safe(&show)), "TV episode (S01E02)", 0.95, "episode");
            }
        }
        if let Some(c) = re(&MOVIE, r"^(.+?)[ ._\-(\[]+((?:19|20)\d{2})(?:[ ._\-)\]]|$)").captures(stem) {
            let t = title(&c[1]);
            if !t.is_empty() {
                return d(format!("Videos\\Movies\\{} ({})", safe(&t), &c[2]), "Movie title with year", 0.88, "movie");
            }
        }
    }
    // ---- documents by what the name says ----
    let doc_like = matches!(kind, Kind::Document | Kind::Sheet | Kind::Image);
    if doc_like && (has(&["invoice", "invoices", "bill", "receipt", "challan", "inv"]) || low.starts_with("inv-")) && kind != Kind::Image {
        return d(format!("Documents\\Invoices\\{y}"), "Invoice / bill / receipt in the name", 0.92, "invoice");
    }
    if matches!(kind, Kind::Document) && has(&["cv", "resume", "résumé"]) {
        return d("Documents\\CV".into(), "CV / resume in the name", 0.92, "cv");
    }
    if matches!(kind, Kind::Document | Kind::Sheet) && has(&["statement", "estatement", "bank", "salary", "payslip"]) {
        return d(format!("Documents\\Finance\\{y}"), "Statement / bank in the name", 0.9, "finance");
    }
    if matches!(kind, Kind::Document | Kind::Image) && has(&["cnic", "passport", "license", "licence", "certificate", "domicile", "nadra"]) {
        return d("Documents\\Personal".into(), "ID / certificate in the name", 0.9, "personal");
    }
    if matches!(kind, Kind::Document | Kind::Slides | Kind::Sheet) {
        let course = re(&COURSE, r"(?i)(?:^|[^a-z])([a-z]{2,4})[ _-]?(\d{3})(?:[^0-9]|$)").captures(stem).map(|c| format!("{}{}", c[1].to_uppercase(), &c[2]));
        if has(&["semester", "assignment", "lecture", "lectures", "quiz", "syllabus", "midterm", "finalterm", "handout", "notes"]) || course.is_some() {
            return d(format!("Documents\\Study\\{}", course.unwrap_or_else(|| "General".into())), "Study material in the name", 0.88, "study");
        }
    }
    if kind == Kind::Installer && (has(&["setup", "install", "installer", "x64", "x86", "win64", "win32", "amd64"]) || ext == "msi") {
        return d("Software\\Installers".into(), "Installer", 0.92, "installer");
    }
    if kind == Kind::Audio {
        if let Some(c) = re(&ARTIST, r"^([^\-]{2,40}?)\s+-\s+.{2,}$").captures(stem) {
            return d(format!("Music\\{}", safe(c[1].trim())), "Artist - Title", 0.86, "artist");
        }
    }
    // ---- by kind only (never enough for Auto on its own) ----
    let by_kind = match kind {
        Kind::Image => "Pictures",
        Kind::Video => "Videos",
        Kind::Audio => "Music",
        Kind::Document => "Documents",
        Kind::Sheet => "Documents\\Spreadsheets",
        Kind::Slides => "Documents\\Presentations",
        Kind::Ebook => return d("Documents\\Books".into(), "E-book", 0.9, "ebook"),
        Kind::Archive => "Archives",
        Kind::Installer => "Software\\Installers",
        Kind::Font => "Fonts",
        Kind::Design => "Design",
        Kind::Torrent => "Torrents",
        // loose scripts and data (project folders never get here: they are kept whole)
        Kind::Code => return d("Code".into(), "Script or code file", 0.5, "kind"),
        // anything else: only ever a suggestion, or Auto with "everything that has a place"
        Kind::Other if !ext.is_empty() && ext.len() <= 12 => return d(format!("Other\\{}", ext.to_uppercase()), "Other file type", 0.4, "kind"),
        Kind::Other => return None,
    };
    d(by_kind.into(), "File type", 0.7, "kind")
}

/// When the name only told us the file *type* (rule "kind"), the words inside a document can say
/// more: an invoice called `scan001.pdf`, a statement called `1.pdf`. Text comes from the
/// "found inside" index (plan §5.10 B). Returns a better decision, or None to keep the old one.
pub fn from_text(file_name: &str, text: &str, mtime_ym: (i32, u32)) -> Option<Decision> {
    let ext = file_name.rsplit('.').next().unwrap_or("").to_lowercase();
    if !matches!(kind_of(&ext), Kind::Document | Kind::Sheet | Kind::Image) { return None; }
    // the first ~3000 characters carry the title / header of most documents
    let head: String = text.chars().take(3000).collect::<String>().to_lowercase();
    let w: std::collections::HashSet<&str> = head.split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()).collect();
    let count = |list: &[&str]| list.iter().filter(|x| w.contains(*x)).count();
    let (y, _) = date_in_name(file_name.rsplit_once('.').map(|x| x.0).unwrap_or(file_name)).unwrap_or(mtime_ym);
    let d = |folder: String, reason: &str, confidence: f32, rule: &'static str| Some(Decision { folder, reason: reason.into(), confidence, rule });
    // two independent signals needed: one stray word in a long text is not enough
    if count(&["invoice", "bill", "receipt", "challan", "vat", "subtotal", "total", "due", "payable"]) >= 2 && (w.contains("invoice") || w.contains("receipt") || w.contains("bill")) {
        return d(format!("Documents\\Invoices\\{y}"), "Looks like an invoice / bill (read inside)", 0.8, "text-invoice");
    }
    if count(&["statement", "account", "balance", "opening", "closing", "iban", "transaction", "transactions"]) >= 3 {
        return d(format!("Documents\\Finance\\{y}"), "Looks like a bank statement (read inside)", 0.8, "text-finance");
    }
    if count(&["identity", "cnic", "nadra", "passport", "nationality", "citizen"]) >= 2 {
        return d("Documents\\Personal".into(), "Looks like an ID document (read inside)", 0.8, "text-personal");
    }
    if count(&["experience", "education", "skills", "objective", "curriculum", "vitae", "references"]) >= 3 {
        return d("Documents\\CV".into(), "Looks like a CV (read inside)", 0.8, "text-cv");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: (i32, u32) = (2026, 12);
    fn f(n: &str) -> Option<String> { classify(n, T).map(|d| d.folder) }
    fn r(n: &str) -> &'static str { classify(n, T).map(|d| d.rule).unwrap_or("none") }

    #[test]
    fn names_land_in_the_right_place() {
        assert_eq!(f("Screenshot 2026-07-19 163620.png").unwrap(), r"Pictures\Screenshots\2026-07");
        assert_eq!(f("IMG-20261214-WA0012.jpg").unwrap(), r"Pictures\WhatsApp\2026");
        assert_eq!(f("WhatsApp Video 2026-03-01 at 10.00.mp4").unwrap(), r"Videos\WhatsApp\2026");
        assert_eq!(f("IMG_1234.JPG").unwrap(), r"Pictures\Camera\2026\12");
        assert_eq!(f("20260514_101112.jpg").unwrap(), r"Pictures\Camera\2026\05");
        assert_eq!(f("The.Big.Show.S02E05.1080p.WEB.mkv").unwrap(), r"Videos\Shows\The Big Show\Season 2");
        assert_eq!(f("some_show 3x07 HDTV.mp4").unwrap(), r"Videos\Shows\Some Show\Season 3");
        assert_eq!(f("Inception (2010) 720p.mkv").unwrap(), r"Videos\Movies\Inception (2010)");
        assert_eq!(f("Invoice_KE_Nov.pdf").unwrap(), r"Documents\Invoices\2026");
        assert_eq!(f("INV-20260301-PTCL.pdf").unwrap(), r"Documents\Invoices\2026");
        assert_eq!(f("bill_march.xlsx").unwrap(), r"Documents\Invoices\2026");
        assert_eq!(f("Alex CV 2026.docx").unwrap(), r"Documents\CV");
        assert_eq!(f("HBL e-Statement Nov.pdf").unwrap(), r"Documents\Finance\2026");
        assert_eq!(f("cnic front.jpg").unwrap(), r"Documents\Personal");
        assert_eq!(f("CS519 assignment 2.docx").unwrap(), r"Documents\Study\CS519");
        assert_eq!(f("semester plan.pdf").unwrap(), r"Documents\Study\General");
        assert_eq!(f("VSCodeUserSetup-x64-1.96.exe").unwrap(), r"Software\Installers");
        assert_eq!(f("Atif Aslam - Tera Hone Laga Hoon.mp3").unwrap(), r"Music\Atif Aslam");
        assert_eq!(f("book.epub").unwrap(), r"Documents\Books");
    }

    #[test]
    fn no_false_friends() {
        // "bill" inside other words / wrong kind of file
        assert_eq!(r("Billie Eilish - Ocean Eyes.mp3"), "artist");
        assert_eq!(r("billing_system_design.pdf"), "kind");
        assert_eq!(r("cvs_export.csv"), "kind", "cv must be a whole word");
        assert_eq!(r("invoice.png"), "kind", "invoice rule is for documents, not images");
        assert_eq!(r("screenshot_tool.exe"), "kind", "screenshot rule only for images/videos");
        // loose code / unknown types: only a by-type suggestion (never Auto unless "everything";
        // files inside project folders never reach the classifier)
        assert_eq!(r("main.rs"), "kind");
        assert_eq!(f("main.rs").unwrap(), "Code");
        assert_eq!(r("mystery.xyz"), "kind");
        assert_eq!(f("mystery.xyz").unwrap(), r"Other\XYZ");
        assert!(classify("mystery.xyz", (2026, 1)).unwrap().confidence < 0.85, "never sure");
        assert_eq!(r("noextension"), "none");
    }

    #[test]
    fn confidence_tiers() {
        assert!(classify("Screenshot 1.png", T).unwrap().confidence >= 0.85);
        assert!(classify("photo.png", T).unwrap().confidence < 0.85, "type alone never auto-moves");
        assert!(classify("report.pdf", T).unwrap().confidence < 0.85);
    }

    #[test]
    fn text_upgrades_type_only_documents() {
        let inv = "Northwind Traders  Tax Invoice No 4471  Subtotal 10,000 VAT 1,500 Total 11,500 Due 30 days";
        assert_eq!(from_text("1.pdf", inv, T).unwrap().folder, r"Documents\Invoices\2026");
        let st = "HBL Account Statement  Opening balance 1,000  Closing balance 2,000  Transactions";
        assert_eq!(from_text("scan002.pdf", st, T).unwrap().rule, "text-finance");
        assert_eq!(from_text("x.pdf", "Islamic Republic of Pakistan NADRA Identity Card citizen", T).unwrap().rule, "text-personal");
        // one stray word is not enough, and text never applies to non-documents
        assert!(from_text("essay.pdf", "In this essay the total argument is…", T).is_none());
        assert!(from_text("song.mp3", inv, T).is_none());
        // below Auto: content-only guesses always wait for the user
        assert!(from_text("1.pdf", inv, T).unwrap().confidence < 0.85);
    }

    #[test]
    fn unsafe_names_are_cleaned() {
        assert_eq!(f("A:B?.S01E01.mkv").unwrap(), r"Videos\Shows\A B\Season 1");
    }
}
