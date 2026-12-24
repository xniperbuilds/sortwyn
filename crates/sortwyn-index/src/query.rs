//! Search language (Everything-style) and the parallel matcher.
//!
//! `invoice 2026`        both words (AND)          `a | b` / `a|b`   either (OR)
//! `!temp`               not                        `"exact phrase"`  with spaces
//! `*.pdf`, `IMG_????`   wildcards on the name      `docs\2026`       text with `\` matches the path
//! `ext:pdf;docx`        extension(s)               `size:>100mb` `size:1mb..10mb` `size:empty`
//! `dm:today|yesterday|thisweek|lastweek|last7days|last30days|thismonth|lastmonth|thisyear|lastyear|2026|2026-12|2026-12-22`
//! `path:downloads`      text anywhere in the path  `folder:` / `file:` only folders / files (`folder:abc` = folders named *abc*)
//! `drive:D`             one volume                 `regex:^IMG_\d+`  regular expression on the name
use rayon::prelude::*;
use regex::Regex;

use crate::index::{Index, FLAG_DELETED, FLAG_DIR, FLAG_HIDDEN, FLAG_SYSTEM};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError(pub String);

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy { #[default] Name, Path, Size, Date }

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub limit: usize,
    pub sort: SortBy,
    pub descending: bool,
    pub include_hidden: bool,
}

impl Default for SearchOptions {
    fn default() -> Self { SearchOptions { limit: 1000, sort: SortBy::Name, descending: false, include_hidden: true } }
}

#[derive(Debug)]
enum Cond {
    Text(String),
    Path(String),
    Name(Regex),
    Ext(Vec<String>),
    Size(u64, u64), // inclusive range
    Date(i64, i64), // half-open FILETIME range
    Dirs,
    Files,
    Drive(char),
    Not(Box<Cond>),
    Any(Vec<Cond>),
    All(Vec<Cond>),
}

impl Cond {
    /// Rough cost so cheap tests run first.
    fn cost(&self) -> u8 {
        match self {
            Cond::Dirs | Cond::Files | Cond::Drive(_) | Cond::Size(..) | Cond::Date(..) => 0,
            Cond::Ext(_) | Cond::Text(_) => 1,
            Cond::Name(_) => 2,
            Cond::Path(_) => 3,
            Cond::Not(c) => c.cost(),
            Cond::Any(v) | Cond::All(v) => v.iter().map(|c| c.cost()).max().unwrap_or(0),
        }
    }
}

#[derive(Debug, Default)]
pub struct Query { all: Vec<Cond> }

/// Splits on spaces outside quotes; quotes are kept so the atom parser sees them.
fn tokens(q: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut inq = false;
    for ch in q.chars() {
        match ch {
            '"' => { inq = !inq; cur.push(ch); }
            c if c.is_whitespace() && !inq => { if !cur.is_empty() { out.push(std::mem::take(&mut cur)); } }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() { out.push(cur); }
    // "a | b" written with spaces around the bar -> one token "a|b"
    let mut joined: Vec<String> = vec![];
    let mut i = 0;
    while i < out.len() {
        if out[i] == "|" && !joined.is_empty() && i + 1 < out.len() {
            let last = joined.pop().unwrap();
            joined.push(format!("{last}|{}", out[i + 1]));
            i += 2;
        } else {
            joined.push(out[i].clone());
            i += 1;
        }
    }
    joined
}

fn split_bars(t: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut inq = false;
    for ch in t.chars() {
        match ch {
            '"' => { inq = !inq; cur.push(ch); }
            '|' if !inq => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

fn parse_size(v: &str) -> Result<(u64, u64), QueryError> {
    let num = |s: &str| -> Result<u64, QueryError> {
        let s = s.trim().to_lowercase();
        let (n, mul) = [("tb", 1u64 << 40), ("gb", 1 << 30), ("mb", 1 << 20), ("kb", 1 << 10), ("b", 1)]
            .iter()
            .find(|(u, _)| s.ends_with(u))
            .map(|(u, m)| (&s[..s.len() - u.len()], *m))
            .unwrap_or((&s[..], 1));
        let f: f64 = n.trim().parse().map_err(|_| QueryError(format!("size: '{s}' is not a size")))?;
        if !(f >= 0.0) { return Err(QueryError("size: must be zero or more".into())); }
        Ok((f * mul as f64) as u64)
    };
    let v = v.trim();
    if v == "empty" { return Ok((0, 0)); }
    if let Some((a, b)) = v.split_once("..") {
        let (a, b) = (num(a)?, num(b)?);
        return Ok((a.min(b), a.max(b)));
    }
    if let Some(x) = v.strip_prefix(">=") { return Ok((num(x)?, u64::MAX)); }
    if let Some(x) = v.strip_prefix("<=") { return Ok((0, num(x)?)); }
    if let Some(x) = v.strip_prefix('>') { return Ok((num(x)?.saturating_add(1), u64::MAX)); }
    if let Some(x) = v.strip_prefix('<') { return Ok((0, num(x)?.saturating_sub(1))); }
    let x = num(v.strip_prefix('=').unwrap_or(v))?;
    Ok((x, x))
}

fn glob_regex(g: &str) -> Result<Regex, QueryError> {
    let mut r = String::from("^");
    for c in g.chars() {
        match c {
            '*' => r.push_str(".*"),
            '?' => r.push('.'),
            c => r.push_str(&regex::escape(&c.to_string())),
        }
    }
    r.push('$');
    Regex::new(&r).map_err(|e| QueryError(e.to_string()))
}

fn atom(t: &str, now: i64) -> Result<Cond, QueryError> {
    if let Some(rest) = t.strip_prefix('!') {
        if rest.is_empty() { return Err(QueryError("'!' needs something after it".into())); }
        return Ok(Cond::Not(Box::new(atom(rest, now)?)));
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return Ok(Cond::Text(t[1..t.len() - 1].to_lowercase()));
    }
    if let Some((k, v)) = t.split_once(':') {
        let v = v.trim_matches('"');
        match k.to_lowercase().as_str() {
            "ext" => {
                let exts: Vec<String> = v.split([';', ',']).map(|e| e.trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
                if exts.is_empty() { return Err(QueryError("ext: needs an extension, e.g. ext:pdf".into())); }
                return Ok(Cond::Ext(exts));
            }
            "size" => { let (a, b) = parse_size(v)?; return Ok(Cond::Size(a, b)); }
            "dm" | "datemodified" => {
                let (a, b) = crate::time::range(&v.to_lowercase(), now)
                    .ok_or_else(|| QueryError(format!("dm: '{v}' is not a date (try today, lastweek, 2026-12)")))?;
                return Ok(Cond::Date(a, b));
            }
            "path" => return Ok(Cond::Path(v.to_lowercase())),
            "folder" => return Ok(with_text(Cond::Dirs, v)),
            "file" => return Ok(with_text(Cond::Files, v)),
            "drive" => {
                let c = v.chars().next().filter(|c| c.is_ascii_alphabetic())
                    .ok_or_else(|| QueryError("drive: needs a letter, e.g. drive:D".into()))?;
                return Ok(Cond::Drive(c.to_ascii_uppercase()));
            }
            "regex" => {
                let re = regex::RegexBuilder::new(v).case_insensitive(true).size_limit(1 << 20).build()
                    .map_err(|e| QueryError(format!("regex: {e}")))?;
                return Ok(Cond::Name(re));
            }
            _ => {} // e.g. C:\Users — falls through to path text
        }
    }
    let low = t.to_lowercase();
    if low.contains('*') || low.contains('?') { return Ok(Cond::Name(glob_regex(&low)?)); }
    if low.contains('\\') { return Ok(Cond::Path(low)); }
    Ok(Cond::Text(low))
}

fn with_text(kind: Cond, v: &str) -> Cond {
    if v.is_empty() { kind } else { Cond::All(vec![kind, Cond::Text(v.to_lowercase())]) }
}

impl Query {
    pub fn parse(q: &str) -> Result<Query, QueryError> { Self::parse_at(q, crate::time::now()) }

    /// `now` is injectable so tests of `dm:` are stable.
    pub fn parse_at(q: &str, now: i64) -> Result<Query, QueryError> {
        let mut all = vec![];
        for tok in tokens(q) {
            let alts = split_bars(&tok);
            let mut conds: Vec<Cond> = alts.iter().map(|a| atom(a, now)).collect::<Result<_, _>>()?;
            if conds.is_empty() { continue; }
            all.push(if conds.len() == 1 { conds.pop().unwrap() } else { Cond::Any(conds) });
        }
        all.sort_by_key(|c| c.cost());
        Ok(Query { all })
    }

    pub fn is_empty(&self) -> bool { self.all.is_empty() }

    fn test(c: &Cond, idx: &Index, r: usize, path: &mut Option<String>) -> bool {
        match c {
            Cond::Text(s) => idx.lower(r).contains(s.as_str()),
            Cond::Name(re) => re.is_match(idx.lower(r)),
            Cond::Ext(list) => {
                let n = idx.lower(r);
                idx.flags[r] & FLAG_DIR == 0 && n.rfind('.').map(|i| &n[i + 1..]).is_some_and(|e| list.iter().any(|x| x == e))
            }
            Cond::Size(a, b) => idx.flags[r] & FLAG_DIR == 0 && (*a..=*b).contains(&idx.size[r]),
            Cond::Date(a, b) => (*a..*b).contains(&idx.mtime[r]),
            Cond::Dirs => idx.flags[r] & FLAG_DIR != 0,
            Cond::Files => idx.flags[r] & FLAG_DIR == 0,
            Cond::Drive(d) => idx.vols.get(idx.vol[r] as usize).and_then(|v| v.root.chars().next()).is_some_and(|c| c.to_ascii_uppercase() == *d),
            Cond::Path(s) => {
                let p = path.get_or_insert_with(|| idx.path(r as u32).to_lowercase());
                p.contains(s.as_str())
            }
            Cond::Not(inner) => !Self::test(inner, idx, r, path),
            Cond::Any(v) => v.iter().any(|c| Self::test(c, idx, r, path)),
            Cond::All(v) => v.iter().all(|c| Self::test(c, idx, r, path)),
        }
    }

    /// Plain words of the query (top level, not negated) — what "found inside" searches for.
    pub fn text_terms(&self) -> Vec<String> {
        self.all.iter().filter_map(|c| if let Cond::Text(s) = c { Some(s.clone()) } else { None }).collect()
    }

    /// For a document found by its contents: do all the *other* conditions hold (ext:, size:,
    /// dm:, path:, folder/file, drive:, NOT …)? Plain words are skipped — the text matched them.
    pub fn matches_file(&self, name: &str, path: &str, size: u64, mtime: i64, dir: bool) -> bool {
        let (name, path) = (name.to_lowercase(), path.to_lowercase());
        fn t(c: &Cond, name: &str, path: &str, size: u64, mtime: i64, dir: bool, top: bool) -> bool {
            match c {
                Cond::Text(s) => if top { true } else { name.contains(s.as_str()) },
                Cond::Name(re) => re.is_match(name),
                Cond::Ext(list) => !dir && name.rfind('.').map(|i| &name[i + 1..]).is_some_and(|e| list.iter().any(|x| x == e)),
                Cond::Size(a, b) => !dir && (*a..=*b).contains(&size),
                Cond::Date(a, b) => (*a..*b).contains(&mtime),
                Cond::Dirs => dir,
                Cond::Files => !dir,
                Cond::Drive(d) => path.chars().next().is_some_and(|c| c.to_ascii_uppercase() == *d),
                Cond::Path(s) => path.contains(s.as_str()),
                Cond::Not(i) => !t(i, name, path, size, mtime, dir, false),
                Cond::Any(v) => v.iter().any(|c| t(c, name, path, size, mtime, dir, false)),
                Cond::All(v) => v.iter().all(|c| t(c, name, path, size, mtime, dir, false)),
            }
        }
        self.all.iter().all(|c| t(c, &name, &path, size, mtime, dir, true))
    }

    pub fn matches(&self, idx: &Index, row: u32) -> bool {
        let mut path = None;
        self.all.iter().all(|c| Self::test(c, idx, row as usize, &mut path))
    }

    /// Runs the query on all cores. Returns (sorted rows up to `limit`, total matches).
    pub fn run(&self, idx: &Index, opt: &SearchOptions) -> (Vec<u32>, usize) {
        let skip = FLAG_DELETED | if opt.include_hidden { 0 } else { FLAG_HIDDEN | FLAG_SYSTEM };
        let mut rows: Vec<u32> = (0..idx.len() as u32)
            .into_par_iter()
            .filter(|&r| idx.flags[r as usize] & skip == 0 && self.matches(idx, r))
            .collect();
        let total = rows.len();
        match opt.sort {
            SortBy::Name => rows.par_sort_by(|a, b| idx.lower(*a as usize).cmp(idx.lower(*b as usize))),
            SortBy::Size => rows.par_sort_by_key(|r| idx.size[*r as usize]),
            SortBy::Date => rows.par_sort_by_key(|r| idx.mtime[*r as usize]),
            SortBy::Path => {
                let mut keyed: Vec<(String, u32)> = rows.par_iter().map(|r| (idx.path(*r).to_lowercase(), *r)).collect();
                keyed.par_sort_unstable();
                rows = keyed.into_iter().map(|(_, r)| r).collect();
            }
        }
        if opt.descending { rows.reverse(); }
        rows.truncate(opt.limit);
        (rows, total)
    }
}
