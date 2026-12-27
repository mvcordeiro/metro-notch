//! GitHub PR / CI Pulse widget backend.
//! Fetches the current user's open PRs via `gh pr list --author @me --json number,title,url,statusCheckRollup,reviewDecision`
//! (with global GraphQL fallback when launched outside a git repo) in a background thread with `CREATE_NO_WINDOW`
//! and a 4-minute cache TTL. Clicking a PR opens it directly in the default browser.
use std::cell::{Cell, RefCell};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::shell::Shell;
use crate::{GhPrItem, GhPulseState, MainWindow, Nav};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CACHE_TTL: Duration = Duration::from_secs(240); // 4 minutes

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum CiStatus {
    None = 0,
    Pass = 1,
    Fail = 2,
    Pending = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrEntry {
    pub number: i32,
    pub title: String,
    pub repo: String,
    pub url: String,
    pub ci: CiStatus,
    pub review: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchOutcome {
    Ok(Vec<PrEntry>),
    NotInstalled,
    NotAuthenticated,
    Error(String),
}

// ---- JSON parsing for `gh pr list` & GraphQL fallback ---------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPrListRow {
    number: i32,
    title: String,
    url: String,
    #[serde(default)]
    review_decision: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<CheckItem>>,
}

#[derive(Deserialize)]
struct CheckItem {
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

pub fn aggregate_ci_rollup(items: &[serde_json::Value]) -> CiStatus {
    let mut has_pass = false;
    let mut has_pending = false;
    for item in items {
        let conclusion = item
            .get("conclusion")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let status = item
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let state = item
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();

        let token = if !conclusion.is_empty() {
            conclusion.as_str()
        } else if !state.is_empty() {
            state.as_str()
        } else {
            status.as_str()
        };

        match token {
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "ERROR"
            | "STARTUP_FAILURE" | "STALE" => return CiStatus::Fail,
            "PENDING" | "IN_PROGRESS" | "QUEUED" | "EXPECTED" | "WAITING" | "REQUESTED" => {
                has_pending = true;
            }
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => {
                has_pass = true;
            }
            _ => {
                if status == "IN_PROGRESS" || status == "QUEUED" || status == "PENDING" {
                    has_pending = true;
                }
            }
        }
    }
    if has_pending {
        CiStatus::Pending
    } else if has_pass {
        CiStatus::Pass
    } else {
        CiStatus::None
    }
}

fn aggregate_checks(checks: &[CheckItem]) -> CiStatus {
    let vals: Vec<serde_json::Value> = checks
        .iter()
        .map(|c| {
            serde_json::json!({
                "conclusion": c.conclusion,
                "status": c.status,
                "state": c.state,
            })
        })
        .collect();
    aggregate_ci_rollup(&vals)
}

fn ci_from_state_str(s: &str) -> CiStatus {
    match s.trim().to_ascii_uppercase().as_str() {
        "SUCCESS" => CiStatus::Pass,
        "FAILURE" | "ERROR" => CiStatus::Fail,
        "PENDING" | "EXPECTED" => CiStatus::Pending,
        _ => CiStatus::None,
    }
}

fn repo_from_url(url: &str) -> String {
    // https://github.com/owner/repo/pull/123 -> owner/repo
    let parts: Vec<&str> = url.split('/').collect();
    if parts.len() >= 5 {
        format!("{}/{}", parts[3], parts[4])
    } else {
        String::new()
    }
}

pub fn format_review_decision(raw: Option<&str>, pt: bool) -> String {
    match raw.unwrap_or("").trim().to_ascii_uppercase().as_str() {
        "APPROVED" => if pt { "Aprovado" } else { "Approved" }.into(),
        "CHANGES_REQUESTED" => if pt { "Alterações" } else { "Changes" }.into(),
        "REVIEW_REQUIRED" => if pt { "Revisão" } else { "Review" }.into(),
        _ => String::new(),
    }
}

pub fn parse_pr_list_json(json: &str, pt: bool) -> Result<Vec<PrEntry>, String> {
    let rows: Vec<GhPrListRow> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .take(12)
        .map(|r| {
            let ci = r
                .status_check_rollup
                .as_deref()
                .map(aggregate_checks)
                .unwrap_or(CiStatus::None);
            let repo = repo_from_url(&r.url);
            PrEntry {
                number: r.number,
                title: r.title,
                repo,
                url: r.url,
                ci,
                review: format_review_decision(r.review_decision.as_deref(), pt),
            }
        })
        .collect())
}

pub fn parse_graphql_json(json: &str, pt: bool) -> Result<Vec<PrEntry>, String> {
    let root: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let nodes = root
        .pointer("/data/search/nodes")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "missing search nodes".to_string())?;

    let mut out = Vec::new();
    for n in nodes.iter().take(12) {
        let Some(number) = n.get("number").and_then(|v| v.as_i64()) else {
            continue;
        };
        let title = n
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let url = n
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let repo = n
            .pointer("/repository/nameWithOwner")
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or_else(|| repo_from_url(&url));
        let review = format_review_decision(n.get("reviewDecision").and_then(|v| v.as_str()), pt);
        let state_str = n
            .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ci = ci_from_state_str(state_str);
        out.push(PrEntry {
            number: number as i32,
            title,
            repo,
            url,
            ci,
            review,
        });
    }
    Ok(out)
}

// ---- Subprocess execution (CREATE_NO_WINDOW) ------------------------------------------------

fn run_gh(args: &[&str]) -> Result<std::process::Output, std::io::Error> {
    Command::new("gh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

fn fetch_open_prs(pt: bool) -> FetchOutcome {
    let out = match run_gh(&[
        "pr",
        "list",
        "--author",
        "@me",
        "--json",
        "number,title,url,statusCheckRollup,reviewDecision",
    ]) {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return FetchOutcome::NotInstalled,
        Err(e) => return FetchOutcome::Error(e.to_string()),
    };

    if out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        return match parse_pr_list_json(&stdout, pt) {
            Ok(list) => FetchOutcome::Ok(list),
            Err(e) => FetchOutcome::Error(e),
        };
    }

    let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if stderr.contains("gh auth login")
        || stderr.contains("not logged")
        || stderr.contains("authentication")
    {
        return FetchOutcome::NotAuthenticated;
    }

    // Launched outside a git repo: query all open PRs authored by @me across GitHub via GraphQL.
    if stderr.contains("not a git repository") || stderr.contains("no git remotes") {
        let query = r#"query { search(query: "is:pr is:open author:@me", type: ISSUE, first: 10) { nodes { ... on PullRequest { number title url reviewDecision repository { nameWithOwner } commits(last: 1) { nodes { commit { statusCheckRollup { state } } } } } } } }"#;
        let gql = match run_gh(&["api", "graphql", "-f", &format!("query={query}")]) {
            Ok(o) => o,
            Err(e) => return FetchOutcome::Error(e.to_string()),
        };
        if gql.status.success() {
            let stdout = String::from_utf8_lossy(&gql.stdout);
            return match parse_graphql_json(&stdout, pt) {
                Ok(list) => FetchOutcome::Ok(list),
                Err(e) => FetchOutcome::Error(e),
            };
        }
        let gerr = String::from_utf8_lossy(&gql.stderr).to_lowercase();
        if gerr.contains("auth") || gerr.contains("logged") {
            return FetchOutcome::NotAuthenticated;
        }
        return FetchOutcome::Error(gerr.lines().next().unwrap_or("gh error").to_string());
    }

    FetchOutcome::Error(
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("gh error")
            .to_string(),
    )
}

fn open_url_in_browser(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn local_hhmm() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

// ---- Cache & Slint integration --------------------------------------------------------------

struct Ctx {
    last_fetch: Cell<Option<Instant>>,
    in_flight: Cell<bool>,
    cached: RefCell<Vec<PrEntry>>,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

pub fn is_cache_stale(last: Option<Instant>, now: Instant) -> bool {
    last.map(|t| now.saturating_duration_since(t) >= CACHE_TTL)
        .unwrap_or(true)
}

fn trigger_refresh(ui: &MainWindow, force: bool) {
    let should_run = CTX.with(|c| {
        let b = c.borrow();
        let Some(ctx) = b.as_ref() else { return false };
        if ctx.in_flight.get() {
            return false;
        }
        if force || is_cache_stale(ctx.last_fetch.get(), Instant::now()) {
            ctx.in_flight.set(true);
            true
        } else {
            false
        }
    });
    if !should_run {
        return;
    }

    ui.global::<GhPulseState>().set_loading(true);
    let pt = crate::settings::is_pt();
    let weak = ui.as_weak();

    std::thread::spawn(move || {
        let outcome = fetch_open_prs(pt);
        let synced = local_hhmm();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(u) = weak.upgrade() else { return };
            let g = u.global::<GhPulseState>();
            g.set_loading(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    ctx.in_flight.set(false);
                    ctx.last_fetch.set(Some(Instant::now()));
                    if let FetchOutcome::Ok(ref list) = outcome {
                        *ctx.cached.borrow_mut() = list.clone();
                    }
                }
            });

            match outcome {
                FetchOutcome::Ok(list) => {
                    let rows: Vec<GhPrItem> = list
                        .into_iter()
                        .map(|p| GhPrItem {
                            number: p.number,
                            title: p.title.into(),
                            repo: p.repo.into(),
                            url: p.url.into(),
                            ci_status: p.ci as i32,
                            review: p.review.into(),
                        })
                        .collect();
                    g.set_prs(ModelRc::new(VecModel::from(rows)));
                    g.set_status_msg(Default::default());
                    g.set_updated_at(synced.into());
                }
                FetchOutcome::NotInstalled => {
                    g.set_status_msg(
                        crate::settings::t(
                            "GitHub CLI (gh) not found",
                            "GitHub CLI (gh) não encontrado",
                        )
                        .into(),
                    );
                }
                FetchOutcome::NotAuthenticated => {
                    g.set_status_msg(
                        crate::settings::t("Run `gh auth login`", "Execute `gh auth login`").into(),
                    );
                }
                FetchOutcome::Error(_) => {
                    g.set_status_msg(
                        crate::settings::t("Could not load PRs", "Não foi possível carregar PRs")
                            .into(),
                    );
                }
            }
        });
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    CTX.with(|c| {
        *c.borrow_mut() = Some(Ctx {
            last_fetch: Cell::new(None),
            in_flight: Cell::new(false),
            cached: RefCell::new(Vec::new()),
        });
    });

    let g = ui.global::<GhPulseState>();
    {
        let weak = ui.as_weak();
        g.on_refresh(move |force| {
            if let Some(u) = weak.upgrade() {
                trigger_refresh(&u, force);
            }
        });
    }
    g.on_open_url(move |url| open_url_in_browser(url.as_str()));

    // Refresh lazily only when the island opens on Home and a GitHub Pulse widget is on the grid.
    shell.on_view_change(move |ui| {
        let nav = ui.global::<Nav>();
        if nav.get_open() && nav.get_page() == 0 && crate::home_layout::has_kind(22) {
            trigger_refresh(ui, false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gh_pr_list_and_aggregates_ci_statuses() {
        let raw = r#"[
            {
                "number": 42,
                "title": "feat: add themes pack",
                "url": "https://github.com/mvcordeiro/metro-notch/pull/42",
                "reviewDecision": "APPROVED",
                "statusCheckRollup": [
                    {"conclusion": "SUCCESS", "status": "COMPLETED"},
                    {"state": "SUCCESS"}
                ]
            },
            {
                "number": 43,
                "title": "fix: tray hitbox",
                "url": "https://github.com/mvcordeiro/metro-notch/pull/43",
                "reviewDecision": "CHANGES_REQUESTED",
                "statusCheckRollup": [
                    {"conclusion": "SUCCESS", "status": "COMPLETED"},
                    {"conclusion": "FAILURE", "status": "COMPLETED"}
                ]
            },
            {
                "number": 44,
                "title": "chore: bump deps",
                "url": "https://github.com/mvcordeiro/metro-notch/pull/44",
                "reviewDecision": "REVIEW_REQUIRED",
                "statusCheckRollup": [
                    {"conclusion": "", "status": "IN_PROGRESS"}
                ]
            }
        ]"#;
        let prs = parse_pr_list_json(raw, false).unwrap();
        assert_eq!(prs.len(), 3);
        assert_eq!(prs[0].number, 42);
        assert_eq!(prs[0].repo, "mvcordeiro/metro-notch");
        assert_eq!(prs[0].ci, CiStatus::Pass);
        assert_eq!(prs[0].review, "Approved");

        assert_eq!(prs[1].ci, CiStatus::Fail);
        assert_eq!(prs[1].review, "Changes");

        assert_eq!(prs[2].ci, CiStatus::Pending);
        assert_eq!(prs[2].review, "Review");
    }

    #[test]
    fn parses_graphql_fallback_json() {
        let raw = r#"{
            "data": {
                "search": {
                    "nodes": [
                        {
                            "number": 10,
                            "title": "PR pulse widget",
                            "url": "https://github.com/acme/app/pull/10",
                            "reviewDecision": "APPROVED",
                            "repository": { "nameWithOwner": "acme/app" },
                            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "PENDING" } } }] }
                        }
                    ]
                }
            }
        }"#;
        let prs = parse_graphql_json(raw, true).unwrap();
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].repo, "acme/app");
        assert_eq!(prs[0].ci, CiStatus::Pending);
        assert_eq!(prs[0].review, "Aprovado");
    }

    #[test]
    fn cache_ttl_respects_four_minute_window() {
        let now = Instant::now();
        assert!(is_cache_stale(None, now));
        assert!(!is_cache_stale(Some(now - Duration::from_secs(120)), now));
        assert!(is_cache_stale(Some(now - Duration::from_secs(241)), now));
    }
}
