//! Pure, unit-tested helpers: PKCE crypto, URL/base64 codecs, Google API JSON parsing.
use super::time::{parse_date, parse_rfc3339};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    pub id: String,
    pub title: String,
    /// Unix seconds. For all-day events: day number * 86400 (timezone-naive).
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub place: String,
    pub link: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Mail {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub snippet: String,
    /// Unix seconds.
    pub ts: i64,
}

// ---------- hashing / encoding ----------

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7,
        0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url without padding (RFC 7636).
pub fn b64url(data: &[u8]) -> String {
    let mut o = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            o.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    o
}

/// Lenient base64 decode (standard or url alphabet, padding optional).
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn pkce_challenge(verifier: &str) -> String {
    b64url(&sha256(verifier.as_bytes()))
}

pub fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => o.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                o.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            c => o.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

#[derive(Debug, PartialEq)]
pub enum Callback {
    Code { code: String, state: String },
    Denied(String),
    /// Not an OAuth redirect (favicon etc.)
    Other,
}

/// Parse the first line of the loopback HTTP request, e.g. `GET /?code=..&state=.. HTTP/1.1`.
pub fn parse_callback(request_line: &str) -> Callback {
    let mut it = request_line.split_whitespace();
    let (Some("GET"), Some(target)) = (it.next(), it.next()) else { return Callback::Other };
    let Some((_, query)) = target.split_once('?') else { return Callback::Other };
    let (mut code, mut state, mut err) = (None, String::new(), None);
    for kv in query.split('&') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "code" => code = Some(url_decode(v)),
            "state" => state = url_decode(v),
            "error" => err = Some(url_decode(v)),
            _ => {}
        }
    }
    match (code, err) {
        (Some(code), _) => Callback::Code { code, state },
        (None, Some(e)) => Callback::Denied(e),
        _ => Callback::Other,
    }
}

// ---------- text cleanup ----------

pub fn html_unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&n| n <= 8) else {
            o.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let rep = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => ent
                .strip_prefix('#')
                .and_then(|n| if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok() } else { n.parse().ok() })
                .and_then(char::from_u32),
        };
        match rep {
            Some(c) => {
                o.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                o.push('&');
                rest = &rest[1..];
            }
        }
    }
    o.push_str(rest);
    o
}

/// Decode RFC 2047 encoded-words (`=?UTF-8?B?...?=`, `=?UTF-8?Q?...?=`) in a mail header.
pub fn decode_header(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut last_was_word = false;
    while let Some(i) = rest.find("=?") {
        let (before, tail) = rest.split_at(i);
        let parsed = (|| {
            let body = &tail[2..];
            let (charset, r) = body.split_once('?')?;
            let (enc, r) = r.split_once('?')?;
            let end = r.find("?=")?;
            let text = &r[..end];
            let bytes = match enc {
                "B" | "b" => b64_decode(text)?,
                "Q" | "q" => {
                    let t = text.as_bytes();
                    let (mut v, mut k) = (vec![], 0);
                    while k < t.len() {
                        match t[k] {
                            b'_' => v.push(b' '),
                            b'=' if k + 2 < t.len() => {
                                v.push(u8::from_str_radix(text.get(k + 1..k + 3)?, 16).ok()?);
                                k += 2;
                            }
                            c => v.push(c),
                        }
                        k += 1;
                    }
                    v
                }
                _ => return None,
            };
            let s = if charset.eq_ignore_ascii_case("iso-8859-1") || charset.eq_ignore_ascii_case("latin1") {
                bytes.iter().map(|&b| b as char).collect()
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            Some((s, end + 2 + (tail.len() - r.len())))
        })();
        match parsed {
            Some((text, used)) => {
                // whitespace between two adjacent encoded words is dropped
                if !(last_was_word && before.trim().is_empty()) {
                    out.push_str(before);
                }
                out.push_str(&text);
                rest = &tail[used..];
                last_was_word = true;
            }
            None => {
                out.push_str(before);
                out.push_str("=?");
                rest = &tail[2..];
                last_was_word = false;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `"Ada Lovelace" <ada@x.org>` -> `Ada Lovelace`; bare address stays as-is.
pub fn sender_name(from: &str) -> String {
    let from = decode_header(from);
    let from = from.trim();
    if let Some(i) = from.find('<') {
        let name = from[..i].trim().trim_matches('"').trim();
        if !name.is_empty() {
            return name.to_string();
        }
        return from[i + 1..].trim_end_matches('>').trim().to_string();
    }
    from.trim_matches('"').to_string()
}

// ---------- Google API JSON ----------

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Parse a Calendar `events.list` response. Cancelled events are skipped.
pub fn parse_events(v: &Value) -> Vec<Event> {
    let mut out = vec![];
    for it in v["items"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if it["status"] == "cancelled" {
            continue;
        }
        let (st, en) = (&it["start"], &it["end"]);
        let (start, end, all_day) = if let Some(d) = st["dateTime"].as_str() {
            let Some(a) = parse_rfc3339(d) else { continue };
            (a, en["dateTime"].as_str().and_then(parse_rfc3339).unwrap_or(a), false)
        } else if let Some(d) = st["date"].as_str() {
            let Some(a) = parse_date(d) else { continue };
            (a * 86400, en["date"].as_str().and_then(parse_date).map(|e| e * 86400).unwrap_or((a + 1) * 86400), true)
        } else {
            continue;
        };
        let title = s(&it["summary"]);
        out.push(Event {
            id: s(&it["id"]),
            title: if title.trim().is_empty() { "(No title)".into() } else { title },
            start,
            end,
            all_day,
            place: s(&it["location"]).lines().next().unwrap_or("").to_string(),
            link: s(&it["htmlLink"]),
        });
    }
    out
}

/// Parse a Gmail `messages.get?format=metadata` response.
pub fn parse_message(v: &Value) -> Option<Mail> {
    let id = v["id"].as_str()?.to_string();
    let header = |name: &str| {
        v["payload"]["headers"]
            .as_array()
            .and_then(|h| h.iter().find(|x| x["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))))
            .map(|x| s(&x["value"]))
            .unwrap_or_default()
    };
    let subject = decode_header(header("Subject").trim());
    Some(Mail {
        id,
        from: sender_name(&header("From")),
        subject: if subject.is_empty() { "(No subject)".into() } else { subject },
        snippet: html_unescape(v["snippet"].as_str().unwrap_or("")).trim().to_string(),
        ts: v["internalDate"].as_str().and_then(|x| x.parse::<i64>().ok()).map(|ms| ms / 1000).unwrap_or(0),
    })
}

/// Ids from a Gmail `messages.list` response.
pub fn parse_message_ids(v: &Value) -> Vec<String> {
    v["messages"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect()).unwrap_or_default()
}

/// Human message from a Google error body (`{"error":{"message":..}}` or OAuth `{"error_description":..}`).
pub fn api_error(v: &Value) -> String {
    v["error"]["message"].as_str().or(v["error_description"].as_str()).or(v["error"].as_str()).unwrap_or("request failed").to_string()
}

/// Day number for an event's list grouping (all-day events are timezone-naive).
pub fn event_day(e: &Event, offset: i64) -> i64 {
    if e.all_day { e.start.div_euclid(86400) } else { (e.start + offset).div_euclid(86400) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agenda::time::days_from_civil;
    use serde_json::json;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn pkce_rfc7636_example() {
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn base64() {
        assert_eq!(b64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64_decode("Zm9vYg==").unwrap(), b"foob");
        assert_eq!(b64_decode("Zm9vYg").unwrap(), b"foob");
        assert_eq!(b64_decode("w6k").unwrap(), "é".as_bytes());
    }

    #[test]
    fn url_codec() {
        assert_eq!(url_encode("a b&c=é"), "a%20b%26c%3D%C3%A9");
        assert_eq!(url_decode("4%2F0Ab-c%3D%3D+x"), "4/0Ab-c== x");
        assert_eq!(url_decode("100%"), "100%");
    }

    #[test]
    fn callback_parsing() {
        assert_eq!(
            parse_callback("GET /?state=abc&code=4%2F0AX&scope=x HTTP/1.1"),
            Callback::Code { code: "4/0AX".into(), state: "abc".into() }
        );
        assert_eq!(parse_callback("GET /?error=access_denied&state=s HTTP/1.1"), Callback::Denied("access_denied".into()));
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1"), Callback::Other);
        assert_eq!(parse_callback("POST /?code=1 HTTP/1.1"), Callback::Other);
    }

    #[test]
    fn entities() {
        assert_eq!(html_unescape("Don&#39;t &amp; &lt;go&gt; &quot;now&quot; &#x1F600; a&b"), "Don't & <go> \"now\" \u{1F600} a&b");
    }

    #[test]
    fn rfc2047() {
        assert_eq!(decode_header("=?UTF-8?B?w6k=?="), "é");
        assert_eq!(decode_header("=?UTF-8?Q?Caf=C3=A9_ol=C3=A1?="), "Café olá");
        assert_eq!(decode_header("Re: =?utf-8?B?w6k=?= =?utf-8?B?w6k=?= ok"), "Re: éé ok");
        assert_eq!(decode_header("=?ISO-8859-1?Q?Jos=E9?="), "José");
        assert_eq!(decode_header("plain =? text"), "plain =? text");
    }

    #[test]
    fn senders() {
        assert_eq!(sender_name("\"Ada Lovelace\" <ada@x.org>"), "Ada Lovelace");
        assert_eq!(sender_name("Bob <bob@x.org>"), "Bob");
        assert_eq!(sender_name("<c@x.org>"), "c@x.org");
        assert_eq!(sender_name("d@x.org"), "d@x.org");
        assert_eq!(sender_name("=?UTF-8?B?w4lsaXNl?= <e@x.org>"), "Élise");
    }

    #[test]
    fn events_parse() {
        let v = json!({"items":[
            {"id":"a","summary":"Standup","start":{"dateTime":"2026-12-09T09:30:00-03:00"},"end":{"dateTime":"2026-12-09T10:00:00-03:00"},"location":"Room 1\nFloor 2","htmlLink":"https://x"},
            {"id":"b","start":{"date":"2026-12-10"},"end":{"date":"2026-12-11"}},
            {"id":"c","status":"cancelled","summary":"Gone","start":{"date":"2026-12-10"}},
            {"id":"d","summary":"Bad","start":{"dateTime":"nope"}}
        ]});
        let e = parse_events(&v);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].title, "Standup");
        assert_eq!(e[0].end - e[0].start, 1800);
        assert_eq!(e[0].start, parse_rfc3339("2026-12-09T12:30:00Z").unwrap());
        assert_eq!(e[0].place, "Room 1");
        assert!(e[1].all_day);
        assert_eq!(e[1].title, "(No title)");
        assert_eq!(e[1].end - e[1].start, 86400);
        assert_eq!(event_day(&e[1], -10800), days_from_civil(2026, 12, 10));
        assert_eq!(event_day(&e[0], -10800), days_from_civil(2026, 12, 9));
    }

    #[test]
    fn messages_parse() {
        let v = json!({"id":"m1","snippet":"Hi &amp; welcome&#39;s","internalDate":"1700000000123","payload":{"headers":[
            {"name":"From","value":"\"Ada\" <a@x.org>"},{"name":"subject","value":"=?UTF-8?B?w6k=?= news"}]}});
        let m = parse_message(&v).unwrap();
        assert_eq!(m.from, "Ada");
        assert_eq!(m.subject, "é news");
        assert_eq!(m.snippet, "Hi & welcome's");
        assert_eq!(m.ts, 1700000000);
        assert!(parse_message(&json!({})).is_none());
        assert_eq!(parse_message_ids(&json!({"messages":[{"id":"x"},{"id":"y"}]})), vec!["x", "y"]);
        assert!(parse_message_ids(&json!({"resultSizeEstimate":0})).is_empty());
    }

    #[test]
    fn error_messages() {
        assert_eq!(api_error(&json!({"error":{"message":"Nope"}})), "Nope");
        assert_eq!(api_error(&json!({"error":"invalid_grant","error_description":"Bad"})), "Bad");
    }
}
