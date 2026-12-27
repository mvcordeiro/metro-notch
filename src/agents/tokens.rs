//! Token counts from the logs that agents keep on this computer. Logs only grow, so each pass reads just what was added
//! since the last one; that is what makes a steady background sync affordable.
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const HOURS_5: i64 = 5 * 3600;
pub const DAYS_7: i64 = 7 * 86400;

/// One answer: when (Unix seconds), an id that repeats when the log repeats it, and its tokens.
pub type Entry = (i64, u64, u64);

#[derive(Default)]
struct Read {
    offset: u64,
    entries: Vec<Entry>,
}

/// What has been read so far, per log file.
#[derive(Default)]
pub struct Logs(HashMap<PathBuf, Read>);

pub fn id_of(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Logs {
    /// Tokens in the last 5 hours and the last 7 days. `parse` turns one line into an entry.
    pub fn usage(
        &mut self,
        files: Vec<PathBuf>,
        now: i64,
        parse: fn(&str) -> Option<Entry>,
    ) -> (u64, u64) {
        self.0.retain(|p, _| files.contains(p));
        for path in files {
            let r = self.0.entry(path.clone()).or_default();
            let _ = read_new(&path, r, parse);
            r.entries.retain(|e| e.0 > now - DAYS_7);
        }
        sum(self.0.values().flat_map(|r| r.entries.iter()), now)
    }
}

fn read_new(path: &Path, r: &mut Read, parse: fn(&str) -> Option<Entry>) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < r.offset {
        *r = Read::default(); // rewritten
    }
    if len == r.offset {
        return Ok(());
    }
    file.seek(SeekFrom::Start(r.offset))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 || line.last() != Some(&b'\n') {
            return Ok(()); // the rest of a half-written line comes next time
        }
        r.offset += n as u64;
        r.entries.extend(parse(&String::from_utf8_lossy(&line)));
    }
}

/// An answer that is logged more than once counts once, with its largest number.
fn sum<'a>(entries: impl Iterator<Item = &'a Entry>, now: i64) -> (u64, u64) {
    let mut by_id: HashMap<u64, (i64, u64)> = HashMap::new();
    for &(at, id, tokens) in entries {
        let e = by_id.entry(id).or_insert((at, tokens));
        e.1 = e.1.max(tokens);
    }
    let since = |age: i64| {
        let recent = by_id.values().filter(|(at, _)| *at > now - age);
        recent.map(|(_, t)| t).sum()
    };
    (since(HOURS_5), since(DAYS_7))
}

// ---------- OpenCode keeps a SQLite database; Windows has the reader built in ----------

#[link(name = "winsqlite3", kind = "raw-dylib")]
extern "system" {
    fn sqlite3_open_v2(
        file: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_int64(stmt: *mut c_void, col: c_int) -> i64;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}
const OPEN_READONLY: c_int = 1;
const ROW: c_int = 100;

/// First row of a query with two whole numbers, opened read-only.
fn query_two(db_file: &Path, sql: &str) -> Option<(i64, i64)> {
    let (file, sql) = (
        CString::new(db_file.to_str()?).ok()?,
        CString::new(sql).ok()?,
    );
    let (mut db, mut stmt) = (null_mut(), null_mut());
    // SAFETY: both strings outlive the calls; the statement and the connection are released on every path, and SQLite
    // accepts null for both.
    unsafe {
        let mut out = None;
        if sqlite3_open_v2(file.as_ptr(), &mut db, OPEN_READONLY, std::ptr::null()) == 0 {
            sqlite3_busy_timeout(db, 1000);
            if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, null_mut()) == 0
                && sqlite3_step(stmt) == ROW
            {
                out = Some((sqlite3_column_int64(stmt, 0), sqlite3_column_int64(stmt, 1)));
            }
            sqlite3_finalize(stmt);
        }
        sqlite3_close(db);
        out
    }
}

/// Tokens in the last 5 hours and the last 7 days from OpenCode's database (its times are in milliseconds).
pub fn opencode(db_file: &Path, now: i64) -> Option<(u64, u64)> {
    let (h5, wk) = ((now - HOURS_5) * 1000, (now - DAYS_7) * 1000);
    let sql = format!(
        "SELECT COALESCE(SUM(CASE WHEN at > {h5} THEN n END), 0), COALESCE(SUM(n), 0) FROM (
           SELECT time_created AS at,
             COALESCE(json_extract(data, '$.tokens.input'), 0) + COALESCE(json_extract(data, '$.tokens.output'), 0)
             + COALESCE(json_extract(data, '$.tokens.cache.read'), 0) AS n
           FROM message WHERE time_created > {wk})"
    );
    let (a, b) = query_two(db_file, &sql)?;
    Some((a.max(0) as u64, b.max(0) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn parse(l: &str) -> Option<Entry> {
        let mut p = l.trim().split(' ').map(|x| x.parse::<u64>().ok());
        Some((p.next()?? as i64, p.next()??, p.next()??))
    }

    #[test]
    fn logs_are_read_once_and_in_whole_lines() {
        let path = std::env::temp_dir().join(format!("notch-tokens-{}.jsonl", std::process::id()));
        let now = 1_000_000;
        let old = now - HOURS_5 - 1;
        std::fs::write(
            &path,
            format!("{old} 1 100\n{now} 2 10\n{now} 2 30\n{now} 3"),
        )
        .unwrap();
        let mut logs = Logs::default();
        let files = || vec![path.clone()];
        assert_eq!(
            logs.usage(files(), now, parse),
            (30, 130),
            "repeats count once"
        );
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b" 5\n").unwrap();
        assert_eq!(
            logs.usage(files(), now, parse),
            (35, 135),
            "the half line was kept for later"
        );
        std::fs::write(&path, format!("{now} 9 7\n")).unwrap();
        assert_eq!(
            logs.usage(files(), now, parse),
            (7, 7),
            "a rewritten file starts over"
        );
        assert_eq!(logs.usage(files(), now + DAYS_7, parse), (0, 0));
        let _ = std::fs::remove_file(&path);
        assert_eq!(logs.usage(Vec::new(), now, parse), (0, 0));
    }

    #[test]
    fn a_missing_database_is_no_usage() {
        assert_eq!(opencode(Path::new("Z:/none/opencode.db"), 0), None);
    }
}
