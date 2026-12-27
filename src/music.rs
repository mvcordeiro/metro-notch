//! Music page backend: SMTC (GlobalSystemMediaTransportControls) -> MusicState.
#[path = "like.rs"]
mod like;
use crate::lyrics::{self, Lyrics};
use crate::shell::Shell;
use crate::{LyricLines, MainWindow, MusicState, Nav};
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer, SharedString};
use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

enum Msg {
    Session,
    Props,
    Playback,
    PlayPause,
    Next,
    Prev,
    Seek(f32),
    Like,
}

struct Props {
    title: String,
    artist: String,
    app: String,
    art: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

struct Snapshot {
    has_session: bool,
    props: Option<Props>,
    playing: bool,
    pos_ms: u64,
    dur_ms: u64,
    rate: f64,
}

#[derive(Default)]
struct Local {
    playing: bool,
    pos_ms: u64,
    at: Option<Instant>,
    dur_ms: u64,
    rate: f64,
    key: String,
    lyrics: Lyrics,
}

thread_local! {
    static TICK: slint::Timer = slint::Timer::default();
    static LOCAL: RefCell<Local> = RefCell::new(Local::default());
    static LIKED: RefCell<std::collections::BTreeSet<String>> = RefCell::new(load_liked());
}

fn liked_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("liked.json")
}
fn load_liked() -> std::collections::BTreeSet<String> {
    std::fs::read_to_string(liked_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let (tx, rx) = channel::<Msg>();
    let st = ui.global::<MusicState>();
    macro_rules! cmd {
        ($f:ident, $m:expr) => {{
            let t = tx.clone();
            st.$f(move || {
                let _ = t.send($m);
            });
        }};
    }
    cmd!(on_play_pause, Msg::PlayPause);
    cmd!(on_next, Msg::Next);
    cmd!(on_previous, Msg::Prev);
    {
        let weak = ui.as_weak();
        let t = tx.clone();
        st.on_toggle_like(move || {
            let Some(ui) = weak.upgrade() else { return };
            let key = LOCAL.with(|l| l.borrow().key.clone());
            if key.is_empty() {
                return;
            }
            let on = LIKED.with(|s| {
                let mut s = s.borrow_mut();
                let on = if s.contains(&key) {
                    s.remove(&key);
                    false
                } else {
                    s.insert(key);
                    true
                };
                if let Ok(j) = serde_json::to_string(&*s) {
                    let _ = std::fs::write(liked_path(), j);
                }
                on
            });
            ui.global::<MusicState>().set_liked(on);
            // Windows media sessions have no "like" command: press the app's own shortcut (Spotify, YouTube Music).
            let _ = t.send(Msg::Like);
        });
    }
    {
        let t = tx.clone();
        let weak = ui.as_weak();
        st.on_seek(move |f| {
            let f = f.clamp(0.0, 1.0);
            LOCAL.with(|l| {
                let mut l = l.borrow_mut();
                l.pos_ms = (l.dur_ms as f64 * f as f64) as u64;
                l.at = Some(Instant::now());
            });
            if let Some(ui) = weak.upgrade() {
                render(&ui);
            }
            let _ = t.send(Msg::Seek(f));
        });
    }

    // Local interpolation: a 250 ms ticker that exists only while the island is open on
    // Home/Music and something is playing. Closed or paused = no timer, no wakeups.
    shell.on_view_change(|ui| sync_tick(ui));

    if std::env::var("NOTCH_DEMO").is_ok_and(|v| v == "1") {
        demo(ui);
        return;
    }
    let weak = ui.as_weak();
    let txw = tx.clone();
    std::thread::spawn(move || worker(rx, txw, weak));
}

/// Screenshot aid (NOTCH_DEMO=1): a made-up, paused track instead of the real media session.
fn demo(ui: &MainWindow) {
    let st = ui.global::<MusicState>();
    st.set_has_session(true);
    st.set_playing(false);
    st.set_title("Neon Harbor".into());
    st.set_artist("The Parallels".into());
    st.set_app_name("Demo".into());
    st.set_progress(0.38);
    st.set_elapsed_text("1:22".into());
    st.set_remaining_text("-2:13".into());
    st.set_has_lyrics(true);
    st.set_lyrics(LyricLines {
        prev: "Lights are low along the pier".into(),
        cur: "Carry me to the harbor, slow".into(),
        next: "Every window hums a tune".into(),
        next2: "Under a paper moon".into(),
    });
}

/// Start or stop the progress ticker according to visibility and playback state.
pub fn sync_tick(ui: &MainWindow) {
    let nav = ui.global::<Nav>();
    let page = nav.get_open() && (nav.get_page() == 0 || nav.get_page() == 1);
    // The rail's ring moves by a hair every few seconds; a page or a bubble shows the running time.
    let every = if page || ui.global::<crate::Rail>().get_glance() {
        250
    } else {
        5000
    };
    let want = (page || crate::rail::wants_music(ui)) && LOCAL.with(|l| l.borrow().playing);
    TICK.with(|t| {
        if !want {
            t.stop();
        } else if !t.running() || t.interval() != Duration::from_millis(every) {
            render(ui);
            let weak = ui.as_weak();
            t.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(every),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        render(&ui);
                    }
                },
            );
        }
    });
}

fn render(ui: &MainWindow) {
    let st = ui.global::<MusicState>();
    LOCAL.with(|l| {
        let l = l.borrow();
        let mut pos = l.pos_ms;
        if l.playing {
            if let Some(at) = l.at {
                pos += (at.elapsed().as_millis() as f64 * l.rate) as u64;
            }
        }
        if l.dur_ms > 0 {
            pos = pos.min(l.dur_ms);
        }
        let prog = if l.dur_ms > 0 {
            pos as f32 / l.dur_ms as f32
        } else {
            0.0
        };
        st.set_progress(prog);
        st.set_elapsed_text(fmt(pos).into());
        st.set_remaining_text(format!("-{}", fmt(l.dur_ms.saturating_sub(pos))).into());
        let has = !l.lyrics.is_empty();
        st.set_has_lyrics(has);
        let [p, c, n, n2] = if has {
            lyrics::lines_at(&l.lyrics, pos)
        } else {
            Default::default()
        };
        let cur = st.get_lyrics();
        if cur.prev != p.as_str()
            || cur.cur != c.as_str()
            || cur.next != n.as_str()
            || cur.next2 != n2.as_str()
        {
            st.set_lyrics(LyricLines {
                prev: p.into(),
                cur: c.into(),
                next: n.into(),
                next2: n2.into(),
            });
        }
    });
}

fn fmt(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Re-render the idle title after a language change.
pub fn rerender(ui: &MainWindow) {
    let st = ui.global::<MusicState>();
    if !st.get_has_session() {
        st.set_title(crate::settings::t("Nothing playing", "Nada tocando").into());
    }
}

fn apply(ui: &MainWindow, snap: Snapshot) {
    let st = ui.global::<MusicState>();
    st.set_has_session(snap.has_session);
    st.set_playing(snap.has_session && snap.playing);
    let mut fetch: Option<(String, String, String, u64)> = None;
    if !snap.has_session {
        st.set_title(crate::settings::t("Nothing playing", "Nada tocando").into());
        st.set_artist(SharedString::new());
        st.set_app_name(SharedString::new());
        st.set_has_art(false);
        st.set_art(Default::default());
        LOCAL.with(|l| *l.borrow_mut() = Local::default());
    } else {
        if let Some(p) = snap.props {
            st.set_title(if p.title.is_empty() {
                crate::settings::t("Unknown title", "Título desconhecido").into()
            } else {
                p.title.clone().into()
            });
            st.set_artist(p.artist.clone().into());
            st.set_app_name(p.app.into());
            match p.art {
                Some(buf) => {
                    st.set_art(slint::Image::from_rgba8(buf));
                    st.set_has_art(true);
                }
                None => {
                    st.set_art(Default::default());
                    st.set_has_art(false);
                }
            }
            let key = format!("{}\u{1}{}", p.title, p.artist);
            st.set_liked(LIKED.with(|s| s.borrow().contains(&key)));
            LOCAL.with(|l| {
                let mut l = l.borrow_mut();
                if l.key != key {
                    l.key = key.clone();
                    l.lyrics.clear();
                    if !p.title.is_empty() && crate::prefs::lyrics_on() {
                        fetch = Some((key, p.title, p.artist, snap.dur_ms / 1000));
                    }
                }
            });
        }
        LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            l.playing = snap.playing;
            l.pos_ms = snap.pos_ms;
            l.at = Some(Instant::now());
            l.dur_ms = snap.dur_ms;
            l.rate = snap.rate;
        });
    }
    render(ui);
    sync_tick(ui);
    if let Some((key, title, artist, dur)) = fetch {
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let res = lyrics::fetch(&title, &artist, dur);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                LOCAL.with(|l| {
                    let mut l = l.borrow_mut();
                    if l.key == key {
                        l.lyrics = res.unwrap_or_default();
                    }
                });
                render(&ui);
            });
        });
    }
}

fn pretty_app(id: &str) -> String {
    let id = id.split('!').next().unwrap_or(id);
    let id = id.split('_').next().unwrap_or(id);
    let id = id.strip_suffix(".exe").unwrap_or(id);
    let id = id.rsplit('.').next().unwrap_or(id);
    let mut c = id.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn read_props(s: &Session) -> Option<Props> {
    let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let art = (|| -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        let stream = p.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
        let size = stream.Size().ok()? as u32;
        if size == 0 || size > 20_000_000 {
            return None;
        }
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        reader.LoadAsync(size).ok()?.join().ok()?;
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf).ok()?;
        let mut img = image::load_from_memory(&buf).ok()?.to_rgba8();
        // Square centre crop + Lanczos resample to a fixed 512 px: sharper than letting the renderer scale a tiny thumbnail.
        let side = img.width().min(img.height());
        if side > 0 && (img.width() != 512 || img.height() != 512) {
            let (x, y) = ((img.width() - side) / 2, (img.height() - side) / 2);
            let sq = image::imageops::crop_imm(&img, x, y, side, side).to_image();
            img = image::imageops::resize(&sq, 512, 512, image::imageops::FilterType::Lanczos3);
        }
        Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
            img.as_raw(),
            img.width(),
            img.height(),
        ))
    })();
    Some(Props {
        title: p.Title().map(|t| t.to_string()).unwrap_or_default(),
        artist: p.Artist().map(|t| t.to_string()).unwrap_or_default(),
        app: pretty_app(
            &s.SourceAppUserModelId()
                .map(|t| t.to_string())
                .unwrap_or_default(),
        ),
        art,
    })
}

fn filetime_now_100ns() -> i64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    // 1601 -> 1970 offset in 100ns units
    d.as_nanos() as i64 / 100 + 116_444_736_000_000_000
}

fn read_playback(s: &Session) -> (bool, u64, u64, f64) {
    let info = s.GetPlaybackInfo().ok();
    let playing = info.as_ref().and_then(|i| i.PlaybackStatus().ok()) == Some(Status::Playing);
    let rate = info
        .as_ref()
        .and_then(|i| i.PlaybackRate().ok())
        .and_then(|r| r.Value().ok())
        .filter(|r| *r > 0.0)
        .unwrap_or(1.0);
    let (mut pos, mut dur) = (0u64, 0u64);
    if let Ok(t) = s.GetTimelineProperties() {
        let start = t.StartTime().map(|x| x.Duration).unwrap_or(0);
        let end = t.EndTime().map(|x| x.Duration).unwrap_or(0);
        let p = t.Position().map(|x| x.Duration).unwrap_or(0);
        dur = ((end - start).max(0) / 10_000) as u64;
        let mut p_ms = ((p - start).max(0) / 10_000) as u64;
        // Timeline position is as of LastUpdatedTime; bring it to now.
        if playing {
            if let Ok(u) = t.LastUpdatedTime() {
                let age = (filetime_now_100ns() - u.UniversalTime).clamp(0, 6 * 3_600 * 10_000_000)
                    / 10_000;
                p_ms += (age as f64 * rate) as u64;
            }
        }
        pos = p_ms;
    }
    (playing, pos, dur, rate)
}

/// Skip a track. Browsers (YouTube Music) sometimes accept the request and then just stop: when the call fails, or one and a
/// half seconds later the same title is still there and nothing is playing, press the global media key instead.
fn skip(s: &Session, next: bool) {
    let title = |s: &Session| {
        s.TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|o| o.join().ok())
            .and_then(|p| p.Title().ok())
            .map(|t| t.to_string())
            .unwrap_or_default()
    };
    let before = title(s);
    let op = if next {
        s.TrySkipNextAsync()
    } else {
        s.TrySkipPreviousAsync()
    };
    if !op.and_then(|o| o.join()).unwrap_or(false) {
        like::media_key(next);
        return;
    }
    let s = s.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        let playing = s
            .GetPlaybackInfo()
            .ok()
            .and_then(|i| i.PlaybackStatus().ok())
            == Some(Status::Playing);
        if !playing && title(&s) == before {
            like::media_key(next);
        }
    });
}

struct Subs {
    session: Session,
    tokens: [i64; 3],
}

fn subscribe(s: &Session, tx: &Sender<Msg>) -> Option<Subs> {
    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
    let t0 = s
        .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = a.send(Msg::Props);
            Ok(())
        }))
        .ok()?;
    let t1 = s
        .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = b.send(Msg::Playback);
            Ok(())
        }))
        .ok()?;
    let t2 = s
        .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = c.send(Msg::Playback);
            Ok(())
        }))
        .ok()?;
    Some(Subs {
        session: s.clone(),
        tokens: [t0, t1, t2],
    })
}

fn unsubscribe(s: Subs) {
    let _ = s.session.RemoveMediaPropertiesChanged(s.tokens[0]);
    let _ = s.session.RemovePlaybackInfoChanged(s.tokens[1]);
    let _ = s.session.RemoveTimelinePropertiesChanged(s.tokens[2]);
}

fn worker(rx: Receiver<Msg>, tx: Sender<Msg>, weak: slint::Weak<MainWindow>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Some(mgr) = Manager::RequestAsync().ok().and_then(|o| o.join().ok()) else {
        return;
    };
    let t = tx.clone();
    let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Msg::Session);
        Ok(())
    }));
    let mut subs: Option<Subs> = None;
    let _ = tx.send(Msg::Session);

    while let Ok(first) = rx.recv() {
        // Coalesce bursts of events.
        let mut batch = vec![first];
        while let Ok(m) = rx.recv_timeout(Duration::from_millis(60)) {
            batch.push(m);
        }
        let mut resession = false;
        let mut props = false;
        let mut playback = false;
        for m in batch {
            match m {
                Msg::Session => resession = true,
                Msg::Props => props = true,
                Msg::Playback => playback = true,
                Msg::PlayPause => {
                    if let Some(s) = &subs {
                        let _ = s.session.TryTogglePlayPauseAsync();
                    }
                }
                Msg::Next => {
                    if let Some(s) = &subs {
                        skip(&s.session, true);
                    }
                }
                Msg::Prev => {
                    if let Some(s) = &subs {
                        skip(&s.session, false);
                    }
                }
                Msg::Like => {
                    if let Some(s) = &subs {
                        like::send(
                            &s.session
                                .SourceAppUserModelId()
                                .map(|t| t.to_string())
                                .unwrap_or_default(),
                        );
                    }
                }
                Msg::Seek(f) => {
                    if let Some(s) = &subs {
                        let (_, _, dur, _) = read_playback(&s.session);
                        let ticks = (dur as f64 * f as f64) as i64 * 10_000;
                        let _ = s.session.TryChangePlaybackPositionAsync(ticks);
                    }
                }
            }
        }
        if resession {
            if let Some(old) = subs.take() {
                unsubscribe(old);
            }
            if let Ok(s) = mgr.GetCurrentSession() {
                subs = subscribe(&s, &tx);
            }
            props = true;
        }
        if !(resession || props || playback) {
            continue;
        }
        let snap = match &subs {
            None => Snapshot {
                has_session: false,
                props: None,
                playing: false,
                pos_ms: 0,
                dur_ms: 0,
                rate: 1.0,
            },
            Some(s) => {
                let p = if props { read_props(&s.session) } else { None };
                let (playing, pos_ms, dur_ms, rate) = read_playback(&s.session);
                Snapshot {
                    has_session: true,
                    props: p,
                    playing,
                    pos_ms,
                    dur_ms,
                    rate,
                }
            }
        };
        let w = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = w.upgrade() {
                apply(&ui, snap);
            }
        });
    }
}
