#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

mod agenda;
mod agents;
mod ambient;
mod app_folders;
mod appearance;
mod auto_theme;
mod bt_battery;
mod calc;
mod camera_mirror;
mod color;
mod color_snippets;
mod controls;
mod dock;
mod events;
mod files;
mod gh_pulse;
mod home;
mod home_layout;
mod hud;
mod install;
mod lyrics;
mod meeting;
mod music;
mod ocr;
mod onboarding;
mod prefs;
mod rail;
mod reminders;
mod settings;
mod shelf;
mod shell;
#[cfg(debug_assertions)]
mod shots;
mod sysinfo;
mod timer;
mod updater;
mod wallpaper;
mod weather;
mod wifi;
mod win;
mod win_controls;
mod zones;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        install::uninstall(args.iter().any(|a| a == "--quiet"));
        return;
    }
    if install::wants_install(&args) {
        install::install(args.iter().any(|a| a == "--quiet"));
        return;
    }
    if !win::single_instance() {
        return;
    }
    // The CPU renderer keeps memory ~10x lower than the GPU one for this small, mostly static UI.
    // SLINT_BACKEND still overrides it for debugging.
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let _ = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("software".into())
            .select();
    }
    let ui = MainWindow::new().expect("create window");
    ui.window()
        .on_close_requested(|| slint::CloseRequestResponse::KeepWindowShown);
    ui.set_version_label(concat!("v", env!("CARGO_PKG_VERSION")).into());
    ui.show().expect("show window");
    // The native window is created lazily by the event loop: finish setup once it exists.
    let weak = ui.as_weak();
    let attempts = std::cell::Cell::new(0);
    let timer = std::rc::Rc::new(slint::Timer::default());
    let t2 = timer.clone();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(20),
        move || {
            attempts.set(attempts.get() + 1);
            let Some(ui) = weak.upgrade() else { return };
            match shell::Shell::install(&ui) {
                Some(shell) => {
                    settings::init(&ui, &shell);
                    prefs::init(&ui);
                    home::init(&ui, &shell);
                    home_layout::init(&ui, &shell);
                    music::init(&ui, &shell);
                    timer::init(&ui, &shell);
                    ambient::init(&ui);
                    zones::init(&ui);
                    reminders::init(&ui, &shell);
                    shelf::init(&ui, &shell);
                    weather::init(&ui, &shell);
                    meeting::init(&ui, &shell);
                    agenda::init(&ui, &shell);
                    controls::init(&ui, &shell);
                    onboarding::init(&ui, &shell);
                    hud::init(&ui, &shell);
                    files::init(&ui, &shell);
                    updater::init(&ui);
                    agents::init(&ui);
                    app_folders::init(&ui, &shell);
                    color_snippets::init(&ui, &shell);
                    calc::init(&ui, &shell);
                    gh_pulse::init(&ui, &shell);
                    rail::init(&ui, &shell);
                    t2.stop();
                    #[cfg(debug_assertions)]
                    shots::init(&ui, &shell);
                    // Dev/screenshot aid: NOTCH_PAGE=<n> opens the island on that page and keeps it open.
                    if let Some(n) = std::env::var("NOTCH_PAGE")
                        .ok()
                        .and_then(|v| v.parse::<usize>().ok())
                    {
                        let sh = shell.clone();
                        let w = ui.as_weak();
                        // NOTCH_SUB=<n> additionally selects a Settings sub-tab.
                        let sub = std::env::var("NOTCH_SUB")
                            .ok()
                            .and_then(|v| v.parse::<i32>().ok());
                        slint::Timer::single_shot(
                            std::time::Duration::from_millis(900),
                            move || {
                                if let (Some(sub), Some(ui)) = (sub, w.upgrade()) {
                                    ui.global::<Settings>().set_sub_tab(sub);
                                }
                                sh.open(Some(n));
                                // NOTCH_STEP=<n> jumps the onboarding tour to that step.
                                if let Some(st) = std::env::var("NOTCH_STEP")
                                    .ok()
                                    .and_then(|v| v.parse::<i32>().ok())
                                {
                                    let w2 = w.clone();
                                    slint::Timer::single_shot(
                                        std::time::Duration::from_millis(600),
                                        move || {
                                            if let Some(ui) = w2.upgrade() {
                                                ui.global::<OnboardState>().set_step(st);
                                            }
                                        },
                                    );
                                }
                            },
                        );
                    }
                }
                None if attempts.get() > 200 => panic!("could not find the window handle"),
                None => {}
            }
        },
    );
    let result = slint::run_event_loop_until_quit();
    win_controls::shutdown();
    result.expect("event loop");
}
