//! FILETIME helpers and local calendar ranges for `dm:` filters.
//! FILETIME = 100 ns ticks since 1601-01-01 UTC (what NTFS and Win32 store).
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::{FileTimeToLocalFileTime, LocalFileTimeToFileTime};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

pub const TICKS_PER_DAY: i64 = 864_000_000_000;
const UNIX_EPOCH_FT: i64 = 116_444_736_000_000_000;

fn to_ft(v: i64) -> FILETIME { FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 } }
fn from_ft(f: FILETIME) -> i64 { ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64 }

pub fn now() -> i64 {
    let mut f = to_ft(0);
    unsafe { GetSystemTimeAsFileTime(&mut f) };
    from_ft(f)
}

pub fn utc_to_local(t: i64) -> i64 {
    let mut out = to_ft(0);
    unsafe { FileTimeToLocalFileTime(&to_ft(t), &mut out) };
    from_ft(out)
}

/// lazy: uses the current UTC offset for every date (a DST change between the date and today
/// shifts the boundary by an hour). Upgrade: TzSpecificLocalTimeToSystemTime per date.
pub fn local_to_utc(t: i64) -> i64 {
    let mut out = to_ft(0);
    unsafe { LocalFileTimeToFileTime(&to_ft(t), &mut out) };
    from_ft(out)
}

pub fn from_unix_nanos(n: i128) -> i64 { (n / 100) as i64 + UNIX_EPOCH_FT }

/// Days from 1601-01-01 for a proleptic Gregorian date (Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + 134_774 // 134_774 = days from 1601-01-01 to 1970-01-01
}

/// (year, month, day) for a day number from 1601-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days - 134_774 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Half-open UTC FILETIME range [start, end) for a `dm:` keyword or date, relative to `now_utc`.
pub fn range(spec: &str, now_utc: i64) -> Option<(i64, i64)> {
    let today = utc_to_local(now_utc).div_euclid(TICKS_PER_DAY);
    let (y, m, _) = civil_from_days(today);
    let weekday = (today + 0).rem_euclid(7); // 1601-01-01 was a Monday -> 0 = Monday
    let day = |d: i64| local_to_utc(d * TICKS_PER_DAY);
    let month_start = |y: i64, m: i64| days_from_civil(y, m, 1);
    let next_month = |y: i64, m: i64| if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    let (a, b) = match spec {
        "today" => (today, today + 1),
        "yesterday" => (today - 1, today),
        "thisweek" => (today - weekday, today - weekday + 7),
        "lastweek" => (today - weekday - 7, today - weekday),
        "last7days" => (today - 6, today + 1),
        "last30days" => (today - 29, today + 1),
        "thismonth" => { let (ny, nm) = next_month(y, m); (month_start(y, m), month_start(ny, nm)) }
        "lastmonth" => {
            let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            (month_start(py, pm), month_start(y, m))
        }
        "thisyear" => (days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1)),
        "lastyear" => (days_from_civil(y - 1, 1, 1), days_from_civil(y, 1, 1)),
        _ => {
            let p: Vec<i64> = spec.split('-').map(|s| s.parse().ok()).collect::<Option<_>>()?;
            match p.as_slice() {
                [yy] if (1601..=9999).contains(yy) => (days_from_civil(*yy, 1, 1), days_from_civil(yy + 1, 1, 1)),
                [yy, mm] if (1..=12).contains(mm) => { let (ny, nm) = next_month(*yy, *mm); (month_start(*yy, *mm), month_start(ny, nm)) }
                [yy, mm, dd] if (1..=12).contains(mm) && (1..=31).contains(dd) => {
                    let d0 = days_from_civil(*yy, *mm, *dd);
                    (d0, d0 + 1)
                }
                _ => return None,
            }
        }
    };
    Some((day(a), day(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn civil_roundtrip() {
        for d in [0, 134_774, 154_000, 155_000, 157_000] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(days_from_civil(1601, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 1, 1), 134_774);
    }
    #[test]
    fn ranges_are_ordered() {
        let n = now();
        for k in ["today", "yesterday", "thisweek", "lastweek", "thismonth", "lastmonth", "thisyear", "2026", "2026-12", "2026-02-28"] {
            let (a, b) = range(k, n).unwrap_or_else(|| panic!("{k}"));
            assert!(a < b, "{k}");
        }
        let (a, b) = range("today", n).unwrap();
        assert!(a <= n && n < b);
        assert!(range("2026-13", n).is_none());
        assert!(range("nonsense", n).is_none());
    }
}
