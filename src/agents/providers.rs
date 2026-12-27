use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use super::tokens::{self, Entry, Logs};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum LimitMode {
    QuotaPct = 0,
    LocalUsage = 1,
    Unsupported = 2,
}

#[derive(Clone, Debug)]
pub struct ProviderSnapshot {
    pub id: &'static str,
    pub name: &'static str,
    pub mode: LimitMode,
    pub h5_pct: f32,
    pub wk_pct: f32,
    pub usage_5h: String,
    pub usage_wk: String,
    pub reset_5h: String,
    pub reset_wk: String,
    pub bar1_label: &'static str,
    pub bar2_label: &'static str,
    pub updated_at: String,
    /// Which models the numbers above are for, when the agent counts more than one group.
    pub group: &'static str,
    pub other: Option<OtherGroup>,
}

/// A second set of quotas under the same agent (Antigravity counts Claude and GPT apart from Gemini).
#[derive(Clone, Debug, PartialEq)]
pub struct OtherGroup {
    pub name: &'static str,
    pub h5_pct: f32,
    pub wk_pct: f32,
    pub reset_5h: String,
    pub reset_wk: String,
}

pub trait AgentProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn mode(&self) -> LimitMode;
    fn is_installed(&self) -> bool;
    fn fetch(&self) -> ProviderSnapshot;
    fn fetch_all(&self) -> Vec<ProviderSnapshot> {
        vec![self.fetch()]
    }
    /// Its entry before the first answer; the empty `updated_at` tells.
    fn waiting(&self) -> ProviderSnapshot {
        ProviderSnapshot {
            id: self.id(),
            name: self.name(),
            mode: self.mode(),
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: String::new(),
            usage_wk: String::new(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "5h",
            bar2_label: "7d",
            updated_at: String::new(),
            group: "",
            other: None,
        }
    }
}

pub fn all_providers() -> Vec<Box<dyn AgentProvider>> {
    vec![
        Box::new(AntigravityProvider),
        Box::new(CodexProvider),
        Box::new(CopilotProvider),
        Box::new(ClaudeProvider),
        Box::new(OpenCodeProvider),
        Box::new(AiderProvider),
        Box::new(GeminiProvider),
        Box::new(UnsupportedProvider {
            id: "cursor",
            name: "Cursor",
            bins: &["cursor.cmd", "cursor.exe", "cursor"],
            dirs: &["Programs/cursor/Cursor.exe"],
        }),
        Box::new(UnsupportedProvider {
            id: "windsurf",
            name: "Windsurf",
            bins: &["windsurf.cmd", "windsurf.exe", "windsurf"],
            dirs: &["Programs/Windsurf/Windsurf.exe"],
        }),
    ]
}

pub(super) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub(super) fn find_bin(names: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(&local);
        dirs.push(l.join("agy").join("bin"));
        dirs.push(l.join("Programs"));
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(roaming).join("npm"));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join("AppData").join("Local").join("agy").join("bin"));
        dirs.push(home.join(".local").join("bin"));
    }
    for d in dirs {
        for n in names {
            let p = d.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn has_any_dir(rel_dirs: &[&str]) -> bool {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(h) = home_dir() {
        roots.push(h);
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(a));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(l));
    }
    for r in roots {
        for rel in rel_dirs {
            if r.join(rel).exists() {
                return true;
            }
        }
    }
    false
}

pub fn local_hhmm() -> String {
    #[cfg(windows)]
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        return format!("{:02}:{:02}", st.wHour, st.wMinute);
    }
    #[cfg(not(windows))]
    {
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
    }
}

/// Parse an RFC3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) into Unix epoch seconds.
pub(super) fn parse_iso_utc_epoch(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    // Howard Hinnant civil-to-days since 1970-01-01
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = y_adj.div_euclid(400);
    let yoe = y_adj.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

fn format_reset_delta(diff_secs: i64) -> String {
    let diff = diff_secs.max(0);
    let days = diff / 86400;
    let hours = (diff % 86400) / 3600;
    let mins = (diff % 3600) / 60;
    if days > 0 {
        format!("{}d {}h", days, hours)
    } else if hours > 0 {
        format!("{}h{}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}

fn format_reset_iso_at(s: &str, now_epoch: i64) -> String {
    if let Some(target) = parse_iso_utc_epoch(s) {
        if target > now_epoch {
            return format_reset_delta(target - now_epoch);
        }
    }
    // Fallback: HH:MM slice if already passed or non-UTC
    if let Some(t_pos) = s.find('T') {
        let rest = &s[t_pos + 1..];
        if rest.len() >= 5 {
            return rest[..5].to_string();
        }
    }
    String::new()
}

fn run_with_timeout(bin: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    run_command(cmd, timeout)
}

/// A program and everything it starts, ended together when this is dropped.
struct Family {
    _job: windows::core::Owned<windows::Win32::Foundation::HANDLE>,
}

impl Family {
    fn of(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::*;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job is ours and closed on drop; the child's handle is open for as long as `child` lives.
        unsafe {
            let job = windows::core::Owned::new(CreateJobObjectW(None, None).ok()?);
            SetInformationJobObject(
                *job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            )
            .ok()?;
            AssignProcessToJobObject(*job, HANDLE(child.as_raw_handle())).ok()?;
            Some(Self { _job: job })
        }
    }
}

/// What a program prints, with nothing to read and no window. None when it fails or takes too long.
pub(super) fn run_command(mut cmd: Command, timeout: Duration) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().ok()?;
    // Antigravity leaves a server behind that works on for as long as the answer took, and holds the output open.
    // Whatever this command started ends with it; a server that was already running is not touched.
    let family = Family::of(&child);
    // Drain stdout on a dedicated thread so a full OS pipe buffer can never deadlock try_wait().
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let mut out = stdout;
        let _ = out.read_to_string(&mut s);
        s
    });

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                drop(family);
                let text = reader.join().unwrap_or_default();
                return if status.success() { Some(text) } else { None };
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(family);
                    let _ = reader.join();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                let _ = child.kill();
                drop(family);
                let _ = reader.join();
                return None;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedAgyGroup {
    pub id: &'static str,
    pub name: &'static str,
    pub h5_pct: f32,
    pub wk_pct: f32,
    pub reset_5h: String,
    pub reset_wk: String,
}

/// Parse `agy usage --json` output into per-group used percentages (0..100) and reset hints.
pub fn parse_agy_usage_groups(raw: &str, now_epoch: i64) -> Vec<ParsedAgyGroup> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(groups) = v.pointer("/command/data/groups").and_then(|g| g.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for g in groups {
        let Some(buckets) = g.get("buckets").and_then(|b| b.as_array()) else {
            continue;
        };
        let raw_name = g.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let lower = raw_name.to_ascii_lowercase();
        let (id, name) = if lower.contains("gemini") {
            ("antigravity-gemini", "Gemini")
        } else if lower.contains("claude") || lower.contains("gpt") {
            ("antigravity-claude", "Claude/GPT")
        } else {
            ("antigravity", "Antigravity")
        };
        let mut h5 = -1.0_f32;
        let mut wk = -1.0_f32;
        let mut r5 = String::new();
        let mut rwk = String::new();
        for b in buckets {
            let win = b.get("window").and_then(|w| w.as_str()).unwrap_or("");
            let rem = b.get("remaining_fraction").and_then(|f| f.as_f64());
            let reset = b
                .get("reset_time")
                .and_then(|r| r.as_str())
                .map(|s| format_reset_iso_at(s, now_epoch))
                .unwrap_or_default();
            if let Some(rem_f) = rem {
                let used = ((1.0 - rem_f) * 100.0).clamp(0.0, 100.0) as f32;
                if win == "5h" {
                    h5 = used;
                    r5 = reset;
                } else if win == "weekly" {
                    wk = used;
                    rwk = reset;
                }
            }
        }
        if h5 >= 0.0 || wk >= 0.0 {
            out.push(ParsedAgyGroup {
                id,
                name,
                h5_pct: h5,
                wk_pct: wk,
                reset_5h: r5,
                reset_wk: rwk,
            });
        }
    }
    out
}

struct AntigravityProvider;

impl AgentProvider for AntigravityProvider {
    fn id(&self) -> &'static str {
        "antigravity"
    }
    fn name(&self) -> &'static str {
        "Antigravity"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::QuotaPct
    }
    fn is_installed(&self) -> bool {
        find_bin(&["agy.exe", "agy.cmd", "agy"]).is_some() || has_any_dir(&["agy"])
    }
    fn fetch(&self) -> ProviderSnapshot {
        self.fetch_all()
            .into_iter()
            .next()
            .unwrap_or(ProviderSnapshot {
                id: self.id(),
                name: self.name(),
                mode: self.mode(),
                h5_pct: -1.0,
                wk_pct: -1.0,
                usage_5h: String::new(),
                usage_wk: String::new(),
                reset_5h: String::new(),
                reset_wk: String::new(),
                bar1_label: "5h",
                bar2_label: "7d",
                updated_at: local_hhmm(),
                group: "",
                other: None,
            })
    }
    fn fetch_all(&self) -> Vec<ProviderSnapshot> {
        let updated = local_hhmm();
        let fallback = || {
            vec![ProviderSnapshot {
                id: self.id(),
                name: self.name(),
                mode: self.mode(),
                h5_pct: -1.0,
                wk_pct: -1.0,
                usage_5h: String::new(),
                usage_wk: String::new(),
                reset_5h: String::new(),
                reset_wk: String::new(),
                bar1_label: "5h",
                bar2_label: "7d",
                updated_at: updated.clone(),
                group: "",
                other: None,
            }]
        };
        let Some(bin) = find_bin(&["agy.exe", "agy.cmd", "agy"]) else {
            return fallback();
        };
        let Some(raw) = run_with_timeout(&bin, &["usage", "--json"], Duration::from_secs(15))
        else {
            return fallback();
        };
        let now_epoch = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let groups = parse_agy_usage_groups(&raw, now_epoch);
        if groups.is_empty() {
            return fallback();
        }
        vec![merge_agy_groups(groups, fallback().remove(0))]
    }
}

/// One Antigravity entry: Gemini's numbers first, the other models under them.
fn merge_agy_groups(
    mut groups: Vec<ParsedAgyGroup>,
    mut snap: ProviderSnapshot,
) -> ProviderSnapshot {
    groups.sort_by_key(|g| g.id != "antigravity-gemini");
    let mut groups = groups.into_iter();
    let Some(main) = groups.next() else {
        return snap;
    };
    snap.h5_pct = main.h5_pct;
    snap.wk_pct = main.wk_pct;
    snap.reset_5h = main.reset_5h;
    snap.reset_wk = main.reset_wk;
    if let Some(g) = groups.next() {
        snap.group = main.name;
        snap.other = Some(OtherGroup {
            name: g.name,
            h5_pct: g.h5_pct,
            wk_pct: g.wk_pct,
            reset_5h: g.reset_5h,
            reset_wk: g.reset_wk,
        });
    }
    snap
}

struct CopilotProvider;

fn parse_copilot_quota(
    raw: &str,
    now_epoch: i64,
) -> Option<(f32, f32, String, String, &'static str, &'static str)> {
    let v = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let qs = v.get("quota_snapshots")?.as_object()?;
    let reset_global = v
        .get("quota_reset_date_utc")
        .and_then(|r| r.as_str())
        .map(|s| format_reset_iso_at(s, now_epoch))
        .unwrap_or_default();
    let extract = |key: &str| -> Option<(f32, String)> {
        let obj = qs.get(key)?.as_object()?;
        if obj.get("has_quota").and_then(|q| q.as_bool()) == Some(false) {
            return None;
        }
        if obj
            .get("entitlement")
            .and_then(|e| e.as_f64())
            .is_some_and(|e| e <= 0.0)
        {
            return None;
        }
        if obj
            .get("unlimited")
            .and_then(|u| u.as_bool())
            .unwrap_or(false)
        {
            return None;
        }
        let reset = obj
            .get("quota_reset_date_utc")
            .and_then(|r| r.as_str())
            .map(|s| format_reset_iso_at(s, now_epoch))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| reset_global.clone());
        let rem = obj.get("percent_remaining").and_then(|p| p.as_f64())?;
        let used = (100.0 - rem).clamp(0.0, 100.0) as f32;
        Some((used, reset))
    };
    let mut active: Vec<(f32, String, &'static str)> = Vec::new();
    for (key, label) in [
        ("premium_interactions", "Prem"),
        ("chat", "Chat"),
        ("completions", "Compl."),
    ] {
        if let Some((u, r)) = extract(key) {
            active.push((u, r, label));
        }
    }
    let mut it = active.into_iter();
    let (b1, r1, l1) = it.next()?;
    let (b2, r2, l2) = it.next().unwrap_or((-1.0, String::new(), ""));
    Some((b1, b2, r1, r2, l1, l2))
}

impl AgentProvider for CopilotProvider {
    fn id(&self) -> &'static str {
        "copilot"
    }
    fn name(&self) -> &'static str {
        "GitHub Copilot"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::QuotaPct
    }
    fn is_installed(&self) -> bool {
        find_bin(&[
            "gh.exe",
            "gh.cmd",
            "gh",
            "copilot.cmd",
            "copilot.exe",
            "github-copilot-cli",
        ])
        .is_some()
            || has_any_dir(&[".copilot"])
    }
    fn fetch_all(&self) -> Vec<ProviderSnapshot> {
        // The GitHub CLI is how its quota is read, but having it does not mean having Copilot.
        let snap = self.fetch();
        let own = find_bin(&["copilot.cmd", "copilot.exe", "github-copilot-cli"]).is_some()
            || has_any_dir(&[".copilot"]);
        if own || snap.mode == LimitMode::QuotaPct {
            vec![snap]
        } else {
            Vec::new()
        }
    }
    fn fetch(&self) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot {
            id: self.id(),
            name: self.name(),
            mode: LimitMode::Unsupported,
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: String::new(),
            usage_wk: String::new(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "Prem",
            bar2_label: "Chat",
            updated_at: local_hhmm(),
            group: "",
            other: None,
        };
        let Some(gh) = find_bin(&["gh.exe", "gh.cmd", "gh"]) else {
            return snap;
        };
        let Some(raw) = run_with_timeout(
            &gh,
            &["api", "/copilot_internal/user"],
            Duration::from_secs(8),
        ) else {
            return snap;
        };
        let now_epoch = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if let Some((b1, b2, r1, r2, l1, l2)) = parse_copilot_quota(&raw, now_epoch) {
            snap.mode = LimitMode::QuotaPct;
            snap.h5_pct = b1;
            snap.wk_pct = b2;
            snap.reset_5h = r1;
            snap.reset_wk = r2;
            snap.bar1_label = l1;
            snap.bar2_label = l2;
        }
        snap
    }
}

struct CodexProvider;

/// Ask Codex itself for the current limits. Its session logs only know what they were when it last ran on this computer.
fn codex_live(bin: &Path, timeout: Duration) -> Option<serde_json::Value> {
    let mut cmd = Command::new(bin);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                if v.get("id").and_then(|i| i.as_i64()) == Some(2) {
                    let _ = tx.send(v["result"]["rateLimits"].take());
                    break;
                }
            }
        });
    }
    let version = env!("CARGO_PKG_VERSION");
    let ask = format!(
        "{{\"id\":1,\"method\":\"initialize\",\"params\":{{\"clientInfo\":{{\"name\":\"notch\",\"title\":\"Notch\",\"version\":\"{version}\"}}}}}}\n\
         {{\"method\":\"initialized\"}}\n{{\"id\":2,\"method\":\"account/rateLimits/read\"}}\n"
    );
    let mut stdin = child.stdin.take();
    let sent = stdin
        .as_mut()
        .is_some_and(|i| i.write_all(ask.as_bytes()).and_then(|_| i.flush()).is_ok());
    let limits = if sent {
        rx.recv_timeout(timeout).ok()
    } else {
        None
    };
    // Closing its input ends the server; the wait is for a wrapper script (codex.cmd), which would outlive a kill.
    drop(stdin);
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = child.kill();
    let _ = child.wait();
    limits.filter(|v| v.is_object())
}

/// Used share and reset time of one Codex window, from the live answer or a session log. A window that has run out
/// since the log was written is empty again.
fn codex_window(limits: &serde_json::Value, key: &str, now_epoch: i64) -> Option<(f32, String)> {
    let w = limits.get(key)?;
    let get = |a: &str, b: &str| w.get(a).or_else(|| w.get(b));
    let used = get("usedPercent", "used_percent")?
        .as_f64()?
        .clamp(0.0, 100.0) as f32;
    match get("resetsAt", "resets_at").and_then(|x| x.as_i64()) {
        Some(at) if at <= now_epoch => Some((0.0, String::new())),
        Some(at) => Some((used, format_reset_delta(at - now_epoch))),
        None => Some((used, String::new())),
    }
}

/// True when the limits held any number.
fn fill_codex(snap: &mut ProviderSnapshot, limits: &serde_json::Value, now_epoch: i64) -> bool {
    if let Some((pct, reset)) = codex_window(limits, "primary", now_epoch) {
        (snap.h5_pct, snap.reset_5h) = (pct, reset);
    }
    if let Some((pct, reset)) = codex_window(limits, "secondary", now_epoch) {
        (snap.wk_pct, snap.reset_wk) = (pct, reset);
    }
    snap.h5_pct >= 0.0 || snap.wk_pct >= 0.0
}

impl AgentProvider for CodexProvider {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn name(&self) -> &'static str {
        "Codex"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::QuotaPct
    }
    fn is_installed(&self) -> bool {
        find_bin(&["codex.cmd", "codex.exe", "codex"]).is_some() || has_any_dir(&[".codex"])
    }
    fn fetch(&self) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot {
            id: self.id(),
            name: self.name(),
            mode: self.mode(),
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: String::new(),
            usage_wk: String::new(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "5h",
            bar2_label: "7d",
            updated_at: local_hhmm(),
            group: "",
            other: None,
        };
        let now_epoch = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if let Some(bin) = find_bin(&["codex.exe", "codex.cmd"]) {
            if codex_live(&bin, Duration::from_secs(12))
                .is_some_and(|l| fill_codex(&mut snap, &l, now_epoch))
            {
                return snap;
            }
        }
        let Some(home) = home_dir() else { return snap };
        let sessions = home.join(".codex").join("sessions");
        if !sessions.is_dir() {
            return snap;
        }
        let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
        collect_jsonl(&sessions, &mut files);
        files.sort_by(|a, b| b.0.cmp(&a.0));

        for (_, path) in files.into_iter().take(8) {
            if let Some(tail) = read_tail(&path, 128 * 1024) {
                for line in tail.lines().rev() {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                        continue;
                    };
                    let Some(rl) = v.pointer("/payload/rate_limits") else {
                        continue;
                    };
                    if rl.is_null() {
                        continue;
                    }
                    if fill_codex(&mut snap, rl, now_epoch) {
                        return snap;
                    }
                }
            }
        }
        snap
    }
}

struct ClaudeProvider;

impl AgentProvider for ClaudeProvider {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn name(&self) -> &'static str {
        "Claude Code"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::LocalUsage
    }
    fn is_installed(&self) -> bool {
        find_bin(&["claude.cmd", "claude.exe", "claude"]).is_some() || has_any_dir(&[".claude"])
    }
    fn fetch(&self) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot {
            id: self.id(),
            name: self.name(),
            mode: self.mode(),
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: "0 tok".into(),
            usage_wk: "0 tok".into(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "5h",
            bar2_label: "7d",
            updated_at: local_hhmm(),
            group: "",
            other: None,
        };
        let Some(home) = home_dir() else { return snap };
        if crate::prefs::claude_quota_opt_in() {
            if let Some(l) = super::claude::limits() {
                let now = now_epoch();
                let resets = |w: Option<super::claude::Limit>| {
                    let left = w.and_then(|w| w.resets).map(|r| r - now).filter(|d| *d > 0);
                    left.map(format_reset_delta).unwrap_or_default()
                };
                snap.mode = LimitMode::QuotaPct;
                snap.h5_pct = l.session.map_or(-1.0, |w| w.pct);
                snap.wk_pct = l.week.map_or(-1.0, |w| w.pct);
                snap.reset_5h = resets(l.session);
                snap.reset_wk = resets(l.week);
                return snap;
            }
        }
        let (h5, wk) = log_usage(
            &CLAUDE_LOGS,
            &home.join(".claude").join("projects"),
            parse_claude_line,
        );
        snap.usage_5h = format_tokens(h5);
        snap.usage_wk = format_tokens(wk);
        snap
    }
}

static CLAUDE_LOGS: Mutex<Option<Logs>> = Mutex::new(None);
static GEMINI_LOGS: Mutex<Option<Logs>> = Mutex::new(None);

pub(super) fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Tokens in the last 5 hours and 7 days from every log under a folder that was written to this week.
fn log_usage(
    logs: &Mutex<Option<Logs>>,
    dir: &Path,
    parse: fn(&str) -> Option<Entry>,
) -> (u64, u64) {
    let week = Duration::from_secs(tokens::DAYS_7 as u64);
    let since = SystemTime::now()
        .checked_sub(week)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    collect_jsonl(dir, &mut files);
    let files = files
        .into_iter()
        .filter(|(at, _)| *at >= since)
        .map(|(_, p)| p)
        .collect();
    let mut logs = logs.lock().unwrap_or_else(|e| e.into_inner());
    logs.get_or_insert_with(Logs::default)
        .usage(files, now_epoch(), parse)
}

fn parse_claude_line(line: &str) -> Option<Entry> {
    // Most lines are messages and tool results without numbers: skip those before parsing.
    if !line.contains("\"usage\"") || !line.contains("\"input_tokens\"") {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(line).ok()?;
    let usage = v.pointer("/message/usage")?;
    let n = |k: &str| usage.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let at = parse_iso_utc_epoch(v.get("timestamp")?.as_str()?)?;
    let id = ["/requestId", "/message/id", "/uuid"]
        .iter()
        .find_map(|k| v.pointer(k).and_then(|x| x.as_str()))?;
    let total = n("input_tokens") + n("output_tokens") + n("cache_read_input_tokens");
    Some((at, tokens::id_of(id), total))
}

fn parse_gemini_line(line: &str) -> Option<Entry> {
    if !line.contains("\"tokens\"") {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(line).ok()?;
    let at = parse_iso_utc_epoch(v.get("timestamp")?.as_str()?)?;
    let total = v.pointer("/tokens/total")?.as_u64()?;
    Some((at, tokens::id_of(v.get("id")?.as_str()?), total))
}

struct OpenCodeProvider;

impl AgentProvider for OpenCodeProvider {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn name(&self) -> &'static str {
        "OpenCode"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::LocalUsage
    }
    fn is_installed(&self) -> bool {
        find_bin(&["opencode.cmd", "opencode.exe", "opencode"]).is_some()
            || has_any_dir(&[".local/share/opencode", ".opencode"])
    }
    fn fetch(&self) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot {
            updated_at: local_hhmm(),
            ..self.waiting()
        };
        let db = home_dir().map(|h| h.join(".local/share/opencode/opencode.db"));
        if let Some((h5, wk)) = db.and_then(|db| tokens::opencode(&db, now_epoch())) {
            snap.usage_5h = format_tokens(h5);
            snap.usage_wk = format_tokens(wk);
        }
        snap
    }
}

struct GeminiProvider;

impl AgentProvider for GeminiProvider {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn name(&self) -> &'static str {
        "Gemini CLI"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::LocalUsage
    }
    fn is_installed(&self) -> bool {
        // ~/.gemini is no proof: Antigravity keeps its settings there too
        find_bin(&["gemini.cmd", "gemini.exe", "gemini"]).is_some()
    }
    fn fetch(&self) -> ProviderSnapshot {
        let mut snap = ProviderSnapshot {
            updated_at: local_hhmm(),
            ..self.waiting()
        };
        if let Some(home) = home_dir() {
            let (h5, wk) = log_usage(
                &GEMINI_LOGS,
                &home.join(".gemini").join("tmp"),
                parse_gemini_line,
            );
            snap.usage_5h = format_tokens(h5);
            snap.usage_wk = format_tokens(wk);
        }
        snap
    }
}

struct AiderProvider;

impl AgentProvider for AiderProvider {
    fn id(&self) -> &'static str {
        "aider"
    }
    fn name(&self) -> &'static str {
        "Aider"
    }
    fn mode(&self) -> LimitMode {
        LimitMode::Unsupported
    }
    fn is_installed(&self) -> bool {
        find_bin(&["aider.cmd", "aider.exe", "aider"]).is_some()
            || has_any_dir(&[".aider.conf.yml", ".aider"])
    }
    fn fetch(&self) -> ProviderSnapshot {
        ProviderSnapshot {
            id: self.id(),
            name: self.name(),
            mode: self.mode(),
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: String::new(),
            usage_wk: String::new(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "5h",
            bar2_label: "7d",
            updated_at: local_hhmm(),
            group: "",
            other: None,
        }
    }
}

struct UnsupportedProvider {
    id: &'static str,
    name: &'static str,
    bins: &'static [&'static str],
    dirs: &'static [&'static str],
}

impl AgentProvider for UnsupportedProvider {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn mode(&self) -> LimitMode {
        LimitMode::Unsupported
    }
    fn is_installed(&self) -> bool {
        find_bin(self.bins).is_some() || has_any_dir(self.dirs)
    }
    fn fetch(&self) -> ProviderSnapshot {
        ProviderSnapshot {
            id: self.id,
            name: self.name,
            mode: LimitMode::Unsupported,
            h5_pct: -1.0,
            wk_pct: -1.0,
            usage_5h: String::new(),
            usage_wk: String::new(),
            reset_5h: String::new(),
            reset_wk: String::new(),
            bar1_label: "5h",
            bar2_label: "7d",
            updated_at: local_hhmm(),
            group: "",
            other: None,
        }
    }
}

fn collect_jsonl(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_jsonl(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((mtime, p));
        }
    }
}

fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn format_tokens(t: u64) -> String {
    if t >= 1_000_000_000 {
        format!("{:.1}B tok", t as f64 / 1_000_000_000.0)
    } else if t >= 1_000_000 {
        format!("{:.1}M tok", t as f64 / 1_000_000.0)
    } else if t >= 1_000 {
        format!("{:.1}k tok", t as f64 / 1_000.0)
    } else {
        format!("{} tok", t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_real_agy_usage_json() {
        // Real output captured from `agy usage --json` on this Windows machine.
        let real_json = r#"{"conversation_id":"","status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t89%\t2026-12-19T20:35:00Z\nGemini Models\tFive Hour Limit Remaining\t58%\t2026-12-13T01:35:00Z\nClaude and GPT models\tWeekly Limit Remaining\t50%\t2026-12-20T00:28:23Z\nClaude and GPT models\tFive Hour Limit Remaining\t0%\t2026-12-13T05:28:23Z\n","duration_seconds":0,"num_turns":0,"usage":{"input_tokens":0,"output_tokens":0,"thinking_tokens":0,"cache_read_tokens":0,"total_tokens":0},"command":{"name":"usage","data":{"description":"Within each group, models share a weekly limit and a 5-hour limit.","groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Neon","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","description":"You have used some of your weekly limit.","window":"weekly","remaining_fraction":0.8898984789848328,"reset_time":"2026-12-19T20:35:00Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","description":"You have used some of your 5-hour limit.","window":"5h","remaining_fraction":0.5849335193634033,"reset_time":"2026-12-13T01:35:00Z"}]},{"name":"Claude and GPT models","description":"Models within this group: Claude Opus 5.5, Claude Sonnet 5.5","buckets":[{"id":"3p-weekly","name":"Weekly Limit Remaining","description":"You have hit your 5-hour limit.","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-20T00:28:23Z"},{"id":"3p-5h","name":"Five Hour Limit Remaining","description":"You have hit your 5-hour limit.","window":"5h","remaining_fraction":0,"reset_time":"2026-12-13T05:28:23Z"}]}]}}}"#;
        // Reference timestamp: 2026-12-13T00:38:00Z
        let now = parse_iso_utc_epoch("2026-12-13T00:38:00Z").unwrap();
        let groups = parse_agy_usage_groups(real_json, now);
        assert_eq!(groups.len(), 2);
        // Group 0: Gemini Models -> 5h remaining=0.5849 -> ~41.5% used, weekly remaining=0.8899 -> ~11.0% used
        assert_eq!(groups[0].id, "antigravity-gemini");
        assert_eq!(groups[0].name, "Gemini");
        assert!((groups[0].h5_pct - 41.5066).abs() < 0.05);
        assert!((groups[0].wk_pct - 11.0101).abs() < 0.05);
        assert_eq!(groups[0].reset_5h, "57m");
        assert_eq!(groups[0].reset_wk, "6d 19h");
        // Group 1: Claude and GPT models -> 5h remaining=0 -> 100% used, weekly remaining=0.5 -> 50% used
        assert_eq!(groups[1].id, "antigravity-claude");
        assert_eq!(groups[1].name, "Claude/GPT");
        assert!((groups[1].h5_pct - 100.0).abs() < 0.01);
        assert!((groups[1].wk_pct - 50.0).abs() < 0.01);
        assert_eq!(groups[1].reset_5h, "4h50m");
        assert_eq!(groups[1].reset_wk, "6d 23h");
    }

    #[test]
    fn antigravity_is_one_agent_with_gemini_first() {
        let group = |id, name, h5_pct| ParsedAgyGroup {
            id,
            name,
            h5_pct,
            wk_pct: 1.0,
            reset_5h: String::new(),
            reset_wk: String::new(),
        };
        let blank = AiderProvider.fetch();
        let gemini = group("antigravity-gemini", "Gemini", 5.0);
        let snap = merge_agy_groups(
            vec![
                group("antigravity-claude", "Claude/GPT", 90.0),
                gemini.clone(),
            ],
            blank.clone(),
        );
        assert_eq!((snap.h5_pct, snap.group), (5.0, "Gemini"));
        let other = snap.other.unwrap();
        assert_eq!((other.name, other.h5_pct), ("Claude/GPT", 90.0));
        let alone = merge_agy_groups(vec![gemini], blank);
        assert!(alone.other.is_none() && alone.group.is_empty());
    }

    #[test]
    fn nothing_a_command_started_outlives_it() {
        // The second ping would hold the output open for half a minute.
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "echo done& start /b ping -n 30 127.0.0.1"]);
        let start = Instant::now();
        let said = run_command(cmd, Duration::from_secs(20)).unwrap_or_default();
        assert!(said.contains("done"));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn log_lines_become_entries() {
        let claude = r#"{"timestamp":"2026-12-13T00:38:00Z","requestId":"r1","message":{"usage":{"input_tokens":5,"output_tokens":7,"cache_read_input_tokens":100}}}"#;
        let at = parse_iso_utc_epoch("2026-12-13T00:38:00Z").unwrap();
        assert_eq!(
            parse_claude_line(claude),
            Some((at, tokens::id_of("r1"), 112))
        );
        assert_eq!(parse_claude_line(r#"{"type":"user"}"#), None);
        let gemini = r#"{"id":"m1","timestamp":"2026-12-13T00:38:00Z","type":"gemini","tokens":{"input":9,"output":1,"total":10}}"#;
        assert_eq!(
            parse_gemini_line(gemini),
            Some((at, tokens::id_of("m1"), 10))
        );
    }

    #[test]
    fn codex_limits_live_logged_and_run_out() {
        let live = serde_json::json!({"primary": {"usedPercent": 12, "resetsAt": 7200}, "secondary": {"usedPercent": 40, "resetsAt": 90000}});
        assert_eq!(
            codex_window(&live, "primary", 0),
            Some((12.0, format_reset_delta(7200)))
        );
        let log = serde_json::json!({"primary": {"used_percent": 74.0, "resets_at": 7200}, "secondary": null});
        assert_eq!(
            codex_window(&log, "primary", 3600),
            Some((74.0, format_reset_delta(3600)))
        );
        assert_eq!(
            codex_window(&log, "primary", 7200),
            Some((0.0, String::new())),
            "that window is over"
        );
        assert_eq!(codex_window(&log, "secondary", 0), None);
    }

    #[test]
    fn parse_agy_usage_single_group_fractional() {
        let json = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"window":"weekly","remaining_fraction":0.89,"reset_time":"2026-12-19T20:35:00Z"},{"window":"5h","remaining_fraction":0.58,"reset_time":"2026-12-13T01:35:00Z"}]}]}}}"#;
        let now = parse_iso_utc_epoch("2026-12-13T00:39:00Z").unwrap();
        let groups = parse_agy_usage_groups(json, now);
        assert_eq!(groups.len(), 1);
        assert!((groups[0].h5_pct - 42.0).abs() < 0.1);
        assert!((groups[0].wk_pct - 11.0).abs() < 0.1);
        assert_eq!(groups[0].reset_5h, "56m");
        assert_eq!(groups[0].reset_wk, "6d 19h");
    }

    #[test]
    fn parse_copilot_free_ignores_has_quota_false() {
        let json = r#"{
            "access_type_sku": "free_limited_copilot",
            "quota_reset_date_utc": "2027-01-01T00:00:00.000Z",
            "quota_snapshots": {
                "chat": { "has_quota": true, "entitlement": 200, "unlimited": false, "percent_remaining": 92.1 },
                "completions": { "has_quota": true, "entitlement": 2000, "unlimited": false, "percent_remaining": 100.0 },
                "premium_interactions": { "has_quota": false, "entitlement": 0, "unlimited": false, "percent_remaining": 0.0 }
            }
        }"#;
        let now = parse_iso_utc_epoch("2026-12-13T00:00:00Z").unwrap();
        let (b1, b2, r1, r2, l1, l2) =
            parse_copilot_quota(json, now).expect("should parse active free buckets");
        assert_eq!(l1, "Chat");
        assert!((b1 - 7.9).abs() < 0.05);
        assert_eq!(l2, "Compl.");
        assert!((b2 - 0.0).abs() < 0.01);
        assert_eq!(r1, "19d 0h");
        assert_eq!(r2, "19d 0h");
    }

    #[test]
    fn parse_copilot_pro_ignores_unlimited_and_keeps_premium() {
        let json = r#"{
            "quota_reset_date_utc": "2027-01-01T00:00:00Z",
            "quota_snapshots": {
                "chat": { "has_quota": true, "entitlement": 0, "unlimited": true, "percent_remaining": 100.0 },
                "completions": { "has_quota": true, "unlimited": true, "percent_remaining": 100.0 },
                "premium_interactions": { "has_quota": true, "entitlement": 300, "unlimited": false, "percent_remaining": 65.0 }
            }
        }"#;
        let now = parse_iso_utc_epoch("2026-12-13T00:00:00Z").unwrap();
        let (b1, b2, _, _, l1, l2) =
            parse_copilot_quota(json, now).expect("should parse pro premium bucket");
        assert_eq!(l1, "Prem");
        assert!((b1 - 35.0).abs() < 0.05);
        assert!(b2 < 0.0);
        assert_eq!(l2, "");
    }
}
