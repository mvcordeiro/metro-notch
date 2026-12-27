//! Claude's plan limits, synced the way codenotch does it (https://github.com/vinzdg/codenotch, MIT).
//!
//! Only the standalone Claude Code keeps `~/.claude/.credentials.json` fresh; the desktop app renews a copy of its own.
//! So eight hours after Claude Code last ran, the sign-in in that file is out of date. Shortly before that, Claude Code
//! is started with no prompt: starting up is where it renews the file, and with nothing to answer it then exits. Notch
//! never writes the file and never sends an expired sign-in: the server answers that with an hour of refusals.
//!
//! While the server refuses, `claude /usage` answers instead. It is slower, and not under the same refusal.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use super::providers::{find_bin, home_dir, now_epoch, parse_iso_utc_epoch, run_command};

/// Never ask the server more often than this, unless a limit has reset since.
const ASK_EVERY: i64 = 5 * 60;
/// Claude Code renews only in the last five minutes of a sign-in, so starting it any earlier does nothing.
const RENEW_BEFORE: i64 = 4 * 60;
const RENEW_RETRY: i64 = 10 * 60;
const RENEW_RETRY_MAX: i64 = 60 * 60;
const WAIT_MIN: i64 = 60;
const WAIT_MAX: i64 = 15 * 60;

/// Share used, 0..100, and when it starts over (Unix seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub pct: f32,
    pub resets: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub session: Option<Limit>,
    pub week: Option<Limit>,
}

/// Why the limits are missing or not moving.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    SignedOut,
    Expired,
    Busy,
    Offline,
}

struct State {
    last: Option<Limits>,
    asked: i64,
    wait_until: i64,
    refusals: u32,
    renew_for: i64,
    renew_at: i64,
    renew_fails: u32,
    /// When `claude /usage` was last asked.
    cli_at: i64,
    loaded: bool,
    trouble: Option<Trouble>,
}

static STATE: Mutex<State> = Mutex::new(State {
    last: None,
    asked: 0,
    wait_until: 0,
    refusals: 0,
    renew_for: 0,
    renew_at: 0,
    renew_fails: 0,
    cli_at: 0,
    loaded: false,
    trouble: None,
});
/// Kept apart from `STATE`, which is held while the network or Claude Code answers; the interface reads this one.
static TROUBLE: Mutex<Option<Trouble>> = Mutex::new(None);

pub fn trouble() -> Option<Trouble> {
    *TROUBLE.lock().unwrap_or_else(|e| e.into_inner())
}

struct SignIn {
    token: String,
    /// Unix seconds; `i64::MAX` when the file does not say.
    expires: i64,
    renewable: bool,
}

fn parse_sign_in(text: &str) -> Option<SignIn> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let o = v.get("claudeAiOauth").unwrap_or(&v);
    let field = |k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("").trim();
    let token = field("accessToken");
    (!token.is_empty()).then(|| SignIn {
        token: token.into(),
        expires: o
            .get("expiresAt")
            .and_then(|x| x.as_f64())
            .map_or(i64::MAX, |ms| (ms / 1000.0) as i64),
        renewable: !field("refreshToken").is_empty(),
    })
}

fn read_sign_in(home: &Path) -> Option<SignIn> {
    let file = home.join(".claude").join(".credentials.json");
    parse_sign_in(&std::fs::read_to_string(file).ok()?)
}

/// The limits as well as they are known: fresh, or the last ones read while the server or the sign-in is unavailable.
pub fn limits() -> Option<Limits> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    sync(&mut s);
    *TROUBLE.lock().unwrap_or_else(|e| e.into_inner()) = s.trouble;
    s.last.map(|l| started_over(l, now_epoch()))
}

/// The server first; Claude Code's own answer when the server cannot give one.
fn sync(s: &mut State) {
    let Some(home) = home_dir() else { return };
    if !std::mem::replace(&mut s.loaded, true) {
        // Starting again during a refusal must not make it longer.
        let saved = std::fs::read_to_string(wait_file()).ok();
        s.wait_until = saved.and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    }
    from_server(s, &home);
    let help = matches!(
        s.trouble,
        Some(Trouble::Busy | Trouble::Expired | Trouble::SignedOut)
    );
    if help && ask_due(s.cli_at, now_epoch(), s.last.as_ref()) {
        s.cli_at = now_epoch();
        let said = claude(&USAGE, Duration::from_secs(40));
        if let Some(l) = said.and_then(|text| parse_usage(&text, now_epoch())) {
            s.last = Some(l);
            s.trouble = None;
        }
    }
}

fn wait_file() -> PathBuf {
    crate::settings::data_dir().join("claude-wait.txt")
}

fn from_server(s: &mut State, home: &Path) {
    let Some(mut sign_in) = read_sign_in(home) else {
        s.trouble = Some(Trouble::SignedOut);
        return;
    };
    let now = now_epoch();
    if sign_in.renewable && renew_due(sign_in.expires, now, s.renew_for, s.renew_at, s.renew_fails)
    {
        if s.renew_for != sign_in.expires {
            s.renew_fails = 0;
        }
        (s.renew_for, s.renew_at) = (sign_in.expires, now);
        s.renew_fails += 1;
        claude(&["-p"], Duration::from_secs(30));
        if let Some(new) = read_sign_in(home) {
            sign_in = new;
        }
    }
    let now = now_epoch();
    if sign_in.expires <= now {
        s.trouble = Some(if sign_in.renewable {
            Trouble::Expired
        } else {
            Trouble::SignedOut
        });
        return;
    }
    if now < s.wait_until {
        s.trouble = Some(Trouble::Busy);
        return;
    }
    if !ask_due(s.asked, now, s.last.as_ref()) {
        return;
    }
    s.asked = now;
    match ask(&sign_in.token) {
        Answer::Limits(l) => {
            s.last = Some(l);
            (s.trouble, s.refusals) = (None, 0);
            if s.wait_until != 0 {
                s.wait_until = 0;
                let _ = std::fs::remove_file(wait_file());
            }
        }
        Answer::Refused => s.trouble = Some(Trouble::SignedOut),
        Answer::Busy(retry_after) => {
            s.trouble = Some(Trouble::Busy);
            s.wait_until = now + wait(s.refusals, retry_after);
            s.refusals += 1;
            let _ = std::fs::write(wait_file(), s.wait_until.to_string());
        }
        Answer::Failed => s.trouble = Some(Trouble::Offline),
    }
}

fn renew_due(expires: i64, now: i64, tried_for: i64, tried_at: i64, fails: u32) -> bool {
    if expires.saturating_sub(now) > RENEW_BEFORE {
        return false;
    }
    // A sign-in that did not renew is tried again, on a doubling wait.
    let pause = if tried_for == expires {
        (RENEW_RETRY << fails.saturating_sub(1).min(8)).min(RENEW_RETRY_MAX)
    } else {
        RENEW_RETRY
    };
    tried_at == 0 || now - tried_at >= pause
}

fn ask_due(asked: i64, now: i64, last: Option<&Limits>) -> bool {
    let reset = last.is_some_and(|l| {
        let since = |w: Option<Limit>| {
            w.and_then(|w| w.resets)
                .is_some_and(|r| r <= now && r > asked)
        };
        since(l.session) || since(l.week)
    });
    asked == 0 || reset || now - asked >= ASK_EVERY
}

fn wait(refusals: u32, retry_after: i64) -> i64 {
    (WAIT_MIN << refusals.min(4)).min(WAIT_MAX).max(retry_after)
}

/// A limit whose reset has passed is back at zero.
fn started_over(l: Limits, now: i64) -> Limits {
    let f = |w: Option<Limit>| {
        w.map(|w| match w.resets {
            Some(r) if r <= now => Limit {
                pct: 0.0,
                resets: None,
            },
            _ => w,
        })
    };
    Limits {
        session: f(l.session),
        week: f(l.week),
    }
}

enum Answer {
    Limits(Limits),
    Refused,
    /// Too many requests; the server's own waiting time in seconds, 0 when it gives none.
    Busy(i64),
    Failed,
}

fn ask(token: &str) -> Answer {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into();
    let sent = agent
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("User-Agent", concat!("Notch/", env!("CARGO_PKG_VERSION")))
        .call();
    let Ok(mut resp) = sent else {
        return Answer::Failed;
    };
    match resp.status().as_u16() {
        200 => {
            let body = resp.body_mut().read_json::<serde_json::Value>();
            body.ok()
                .and_then(|v| parse(&v))
                .map_or(Answer::Failed, Answer::Limits)
        }
        401 => Answer::Refused,
        429 => {
            let after = resp
                .headers()
                .get("retry-after")
                .and_then(|h| h.to_str().ok());
            Answer::Busy(after.and_then(|h| h.trim().parse().ok()).unwrap_or(0))
        }
        _ => Answer::Failed,
    }
}

/// `limits` is the newer shape. A window that has just started over is missing there but still has its own field.
fn parse(v: &serde_json::Value) -> Option<Limits> {
    let limit = |w: &serde_json::Value, share: &str| {
        Some(Limit {
            pct: w.get(share)?.as_f64()?.clamp(0.0, 100.0) as f32,
            resets: w
                .get("resets_at")
                .and_then(|r| r.as_str())
                .and_then(parse_iso_utc_epoch),
        })
    };
    let find = |kinds: [&str; 2], field: &str| {
        let list = v.get("limits").and_then(|l| l.as_array());
        let listed = list.and_then(|l| {
            l.iter().find(|w| {
                w.get("kind")
                    .and_then(|k| k.as_str())
                    .is_some_and(|k| kinds.contains(&k))
            })
        });
        listed
            .and_then(|w| limit(w, "percent"))
            .or_else(|| v.get(field).and_then(|w| limit(w, "utilization")))
    };
    let l = Limits {
        session: find(["session", "five_hour"], "five_hour"),
        week: find(["weekly_all", "seven_day"], "seven_day"),
    };
    (l.session.is_some() || l.week.is_some()).then_some(l)
}

/// The desktop app's own copy of Claude Code never writes the file, so starting that one would not help.
fn standalone() -> Option<PathBuf> {
    let own = home_dir()?.join(".local").join("bin").join("claude.exe");
    let found = own
        .is_file()
        .then_some(own)
        .or_else(|| find_bin(&["claude.exe", "claude.cmd"]))?;
    let p = found.to_string_lossy().to_lowercase().replace('/', "\\");
    let desktop = [
        "\\anthropicclaude\\",
        "\\claude\\claude-code\\",
        "\\windowsapps\\",
    ];
    (!desktop.iter().any(|d| p.contains(d))).then_some(found)
}

/// No conversation kept and no MCP servers started: only the numbers.
const USAGE: [&str; 4] = [
    "--print",
    "--no-session-persistence",
    "--strict-mcp-config",
    "/usage",
];

/// What Claude Code prints when it is started with these arguments and nothing to read.
fn claude(args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(standalone()?);
    // Settings inherited from a Claude session or a shell would make it use another sign-in.
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy();
        if name.starts_with("CLAUDE") || name.starts_with("ANTHROPIC_") {
            cmd.env_remove(&k);
        }
    }
    cmd.args(args).current_dir(std::env::temp_dir());
    run_command(cmd, timeout)
}

/// `Current session: 6% used · 41m of 5h · resets Dec 27, 2pm (America/Sao_Paulo)`, and the same for the week.
fn parse_usage(text: &str, now: i64) -> Option<Limits> {
    let line = |start: &str| {
        let l = text.lines().map(str::trim).find(|l| l.starts_with(start))?;
        let (share, rest) = l[start.len()..].split_once("% used")?;
        let pct: f32 = share.trim().parse().ok()?;
        let resets = rest
            .split_once("resets")
            .and_then(|(_, at)| parse_reset(at, now));
        Some(Limit {
            pct: pct.clamp(0.0, 100.0),
            resets,
        })
    };
    let l = Limits {
        session: line("Current session:"),
        week: line("Current week (all models):"),
    };
    (l.session.is_some() || l.week.is_some()).then_some(l)
}

/// `Dec 27, 2pm`, `Sep 7 at 2:59pm` or `Jan 2, 2027, 5am`, in this computer's time zone. Without a year, the nearest one.
fn parse_reset(text: &str, now: i64) -> Option<i64> {
    let text = text.split('(').next()?.to_lowercase();
    let mut words = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty() && *w != "at");
    let month = words.next()?;
    let month = "janfebmaraprmayjunjulaugsepoctnovdec".find(month.get(..3)?)? / 3 + 1;
    let day: u32 = words.next()?.parse().ok()?;
    let mut time = words.next()?;
    let year: Option<i64> = time.parse().ok();
    if year.is_some() {
        time = words.next()?;
    }
    let (clock, pm) = match time.strip_suffix("pm") {
        Some(c) => (c, 12),
        None => (time.strip_suffix("am")?, 0),
    };
    let (h, m) = clock.split_once(':').unwrap_or((clock, "0"));
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    let at = |y: i64| {
        let iso = format!("{y:04}-{month:02}-{day:02}T{:02}:{m:02}:00", h % 12 + pm);
        parse_iso_utc_epoch(&iso).map(crate::agenda::api::local_to_utc)
    };
    match year {
        Some(y) => at(y),
        None => {
            let this = 1970 + now / 31_556_952;
            (this - 1..=this + 1)
                .filter_map(at)
                .min_by_key(|t| (t - now).abs())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_from_both_shapes_of_the_answer() {
        let at = parse_iso_utc_epoch("2026-12-27T17:00:00Z");
        let v = serde_json::json!({
            "limits": [{"kind": "weekly_all", "percent": 51, "resets_at": "2027-01-02T08:00:00Z"},
                       {"kind": "weekly_scoped", "percent": 90, "resets_at": "2027-01-02T08:00:00Z"}],
            "five_hour": {"utilization": 6.0, "resets_at": "2026-12-27T17:00:00Z"},
            "seven_day": {"utilization": 1.0}
        });
        let l = parse(&v).unwrap();
        assert_eq!(
            l.session,
            Some(Limit {
                pct: 6.0,
                resets: at
            })
        );
        assert_eq!(l.week.unwrap().pct, 51.0);
        assert_eq!(parse(&serde_json::json!({"five_hour": null})), None);
        let later = started_over(l, at.unwrap());
        assert_eq!(
            (later.session.unwrap().pct, later.week.unwrap().pct),
            (0.0, 51.0)
        );
    }

    #[test]
    fn the_sign_in_is_renewed_just_before_it_runs_out() {
        let t = 1_000_000;
        assert!(!renew_due(t + RENEW_BEFORE + 1, t, 0, 0, 0));
        assert!(renew_due(t + RENEW_BEFORE, t, 0, 0, 0));
        assert!(
            renew_due(t - 9000, t, 0, 0, 0),
            "also when it has already run out"
        );
        assert!(!renew_due(t, t + 599, t, t, 1) && renew_due(t, t + 600, t, t, 1));
        assert!(!renew_due(t, t + 1199, t, t, 2) && renew_due(t, t + 3600, t, t, 30));
        assert!(!renew_due(i64::MAX, t, 0, 0, 0));
    }

    #[test]
    fn the_server_is_asked_sparingly() {
        let l = Limits {
            session: Some(Limit {
                pct: 9.0,
                resets: Some(500),
            }),
            week: None,
        };
        assert!(ask_due(0, 100, None));
        assert!(
            !ask_due(400, 499, Some(&l)) && ask_due(400, 500, Some(&l)),
            "a reset is news"
        );
        assert!(!ask_due(501, 600, Some(&l)) && ask_due(501, 801, Some(&l)));
        assert_eq!(
            (wait(0, 0), wait(2, 0), wait(9, 0), wait(0, 3600)),
            (60, 240, 900, 3600)
        );
    }

    #[test]
    fn limits_as_claude_code_prints_them() {
        let local = |iso: &str| parse_iso_utc_epoch(iso).map(crate::agenda::api::local_to_utc);
        let now = local("2026-12-27T10:00:00").unwrap();
        let text = "You are using your subscription\n\nCurrent session: 6% used · 41m of 5h · resets Dec 27, 2pm (America/Sao_Paulo)\nCurrent week (all models): 51% used · day 2 of 7 · resets Jan 2, 2027, 5am (America/Sao_Paulo)\nCurrent week (Fable): 90% used\n";
        let l = parse_usage(text, now).unwrap();
        assert_eq!(
            l.session,
            Some(Limit {
                pct: 6.0,
                resets: local("2026-12-27T14:00:00")
            })
        );
        assert_eq!(
            l.week,
            Some(Limit {
                pct: 51.0,
                resets: local("2027-01-02T05:00:00")
            })
        );
        assert_eq!(
            parse_reset(" Jan 2 at 12:30am (UTC)", now),
            local("2027-01-02T00:30:00")
        );
        assert_eq!(parse_usage("Not logged in", now), None);
    }

    #[test]
    fn sign_in_file() {
        let s = parse_sign_in(
            r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"","expiresAt":5000}}"#,
        );
        let s = s.unwrap();
        assert!(s.expires == 5 && !s.renewable);
        assert!(parse_sign_in(r#"{"claudeAiOauth":{"accessToken":"","expiresAt":0}}"#).is_none());
    }
}
