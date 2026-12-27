//! LRCLIB lookup + LRC parsing.
use std::time::Duration;

pub type Lyrics = Vec<(u64, String)>;

/// Parse "[mm:ss.xx] text" lines (multiple stamps per line allowed). Result sorted by time.
pub fn parse_lrc(src: &str) -> Lyrics {
    let mut out: Lyrics = Vec::new();
    for line in src.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            match parse_stamp(&r[..end]) {
                Some(ms) => stamps.push(ms),
                None => {
                    stamps.clear();
                    rest = "";
                    break;
                }
            }
            rest = r[end + 1..].trim_start();
        }
        for ms in stamps {
            out.push((ms, rest.trim().to_string()));
        }
    }
    out.sort_by_key(|l| l.0);
    out
}

fn parse_stamp(s: &str) -> Option<u64> {
    let (m, rest) = s.split_once(':')?;
    let m: u64 = m.trim().parse().ok()?;
    let (sec, frac) = match rest.split_once(['.', ':']) {
        Some((a, b)) => (a, b),
        None => (rest, ""),
    };
    let sec: u64 = sec.trim().parse().ok()?;
    let ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        let v: u64 = digits.parse().ok()?;
        v * 10u64.pow(3 - digits.len() as u32)
    };
    Some(m * 60_000 + sec * 1000 + ms)
}

/// [prev, cur, next, next2] for a playback position.
pub fn lines_at(l: &Lyrics, pos_ms: u64) -> [String; 4] {
    let n = l.partition_point(|x| x.0 <= pos_ms); // number of lines started
    let get = |i: isize| -> String {
        if i < 0 {
            String::new()
        } else {
            l.get(i as usize).map(|x| x.1.clone()).unwrap_or_default()
        }
    };
    let c = n as isize - 1;
    [get(c - 1), get(c), get(c + 1), get(c + 2)]
}

/// Blocking; call from a background thread. Requires duration within 3 s when known.
pub fn fetch(title: &str, artist: &str, duration_s: u64) -> Option<Lyrics> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .into();
    let mut req = agent
        .get("https://lrclib.net/api/get")
        .header("User-Agent", concat!("Notch/", env!("CARGO_PKG_VERSION")))
        .query("track_name", title)
        .query("artist_name", artist);
    if duration_s > 0 {
        req = req.query("duration", duration_s.to_string());
    }
    let mut resp = req.call().ok()?;
    let v: serde_json::Value = resp.body_mut().read_json().ok()?;
    if duration_s > 0 {
        let d = v.get("duration").and_then(|d| d.as_f64())?;
        if (d - duration_s as f64).abs() > 3.0 {
            return None;
        }
    }
    let l = parse_lrc(v.get("syncedLyrics")?.as_str()?);
    if l.is_empty() {
        None
    } else {
        Some(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_and_multi_stamps() {
        let l = parse_lrc("[ar:Someone]\n[00:12.34] Hello\n[01:02.5]World\n[00:01.00][00:30.000] Chorus\n[00:40.00]");
        assert_eq!(l[0], (1000, "Chorus".to_string()));
        assert_eq!(l[1], (12340, "Hello".to_string()));
        assert_eq!(l[2], (30000, "Chorus".to_string()));
        assert_eq!(l[3], (40000, String::new()));
        assert_eq!(l[4], (62500, "World".to_string()));
        assert_eq!(l.len(), 5);
    }

    #[test]
    fn lines_window() {
        let l = parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d");
        assert_eq!(lines_at(&l, 0), ["", "", "a", "b"]);
        assert_eq!(lines_at(&l, 2500), ["a", "b", "c", "d"]);
        assert_eq!(lines_at(&l, 99999), ["c", "d", "", ""]);
    }
}
