//! Home page state: clock, greeting, date. Updated only while the island is open,
//! on a minute-aligned one-shot timer (nothing runs while closed).
use crate::shell::Shell;
use crate::{HomeData, HomeState, MainWindow};
use slint::{ComponentHandle, Timer, TimerMode};
use std::rc::Rc;
use std::time::Duration;
use windows::Win32::System::SystemInformation::GetLocalTime;

const DAYS_PT: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];
const MONTHS_PT: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// Returns seconds until the next minute boundary.
fn apply(ui: &MainWindow) -> u64 {
    let t = unsafe { GetLocalTime() };
    let greeting = match t.wHour {
        5..=11 => crate::settings::t("Good morning", "Bom dia"),
        12..=17 => crate::settings::t("Good afternoon", "Boa tarde"),
        _ => crate::settings::t("Good evening", "Boa noite"),
    };
    let hs = ui.global::<HomeState>();
    hs.set_clock_text(fmt_clock(t.wHour, t.wMinute).into());
    hs.set_greeting(greeting.into());
    let (di, mi) = ((t.wDayOfWeek as usize) % 7, (t.wMonth as usize).clamp(1, 12) - 1);
    hs.set_date_text(if crate::settings::is_pt() {
        format!("{}, {} de {}", DAYS_PT[di], t.wDay, MONTHS_PT[mi]).into()
    } else {
        format!("{}, {} {}", DAYS[di], t.wDay, MONTHS[mi]).into()
    });
    // Extras for the date/calendar widgets
    let hd = ui.global::<HomeData>();
    let pt = crate::settings::is_pt();
    let short_d = if pt { ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"] } else { ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] };
    let short_m = if pt { ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"] } else { ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] };
    hd.set_date_short(if pt { format!("{}, {} {}", short_d[di], t.wDay, short_m[mi]) } else { format!("{}, {} {}", short_d[di], short_m[mi], t.wDay) }.into());
    let mname = if pt { MONTHS_PT[mi] } else { MONTHS[mi] };
    let mut title: String = mname.into();
    if let Some(c) = title.get(0..1).map(|c| c.to_uppercase()) {
        title.replace_range(0..1, &c);
    }
    hd.set_month_title(format!("{} {}", title, t.wYear).into());
    hd.set_weekday_name(if pt { DAYS_PT[di] } else { DAYS[di] }.into());
    hd.set_day(t.wDay as i32);
    hd.set_first_dow(first_weekday(di as i32, t.wDay as i32));
    hd.set_month_days(days_in_month(t.wYear, mi));
    let letters: [&str; 7] = if pt { ["D", "S", "T", "Q", "Q", "S", "S"] } else { ["S", "M", "T", "W", "T", "F", "S"] };
    hd.set_dow_letters(slint::ModelRc::new(slint::VecModel::from(letters.iter().map(|s| slint::SharedString::from(*s)).collect::<Vec<_>>())));
    crate::zones::refresh(ui);
    (60 - t.wSecond as u64).max(1)
}

/// CPU load since the previous sample plus memory load. Called by the System widget only while it is visible.
fn sample(ui: &MainWindow) {
    use std::cell::Cell;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::GetSystemTimes;
    thread_local!(static PREV: Cell<Option<(u64, u64)>> = const { Cell::new(None) });
    let q = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    let hd = ui.global::<HomeData>();
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok() {
        let (i, total) = (q(idle), q(kernel) + q(user)); // kernel time includes idle
        if let Some((pi, pt)) = PREV.with(|p| p.get()) {
            let dt = total.saturating_sub(pt);
            if dt > 0 {
                hd.set_cpu((1.0 - (i.saturating_sub(pi)) as f32 / dt as f32).clamp(0.0, 1.0));
            }
        }
        PREV.with(|p| p.set(Some((i, total))));
    }
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        hd.set_ram(m.dwMemoryLoad as f32 / 100.0);
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let timer = Rc::new(Timer::default());
    let weak = ui.as_weak();
    let shell = shell.clone();

    fn tick(timer: Rc<Timer>, weak: slint::Weak<MainWindow>, shell: Shell) {
        let Some(ui) = weak.upgrade() else { return };
        if !shell.is_open() {
            return; // closed: stop; the next open calls refresh() which restarts us
        }
        let secs = apply(&ui);
        let t2 = timer.clone();
        let (w2, s2) = (weak.clone(), shell.clone());
        // +50ms so we land just after the boundary
        timer.start(TimerMode::SingleShot, Duration::from_millis(secs * 1000 + 50), move || {
            tick(t2.clone(), w2.clone(), s2.clone())
        });
    }

    {
        let (timer, weak, shell) = (timer.clone(), weak.clone(), shell.clone());
        ui.global::<HomeState>().on_refresh(move || {
            timer.stop();
            tick(timer.clone(), weak.clone(), shell.clone());
        });
    }
    {
        let weak = ui.as_weak();
        ui.global::<HomeData>().on_sample(move || {
            if let Some(ui) = weak.upgrade() {
                sample(&ui);
            }
        });
    }
    apply(ui);
}

/// 24-hour in Portuguese, 12-hour (no am/pm) in English.
pub fn fmt_clock(h: u16, m: u16) -> String {
    clock_text(h, m, crate::settings::is_pt())
}

/// 24 h "07:05" for Portuguese, 12 h "7:05" (no am/pm, no padding) otherwise.
fn clock_text(h: u16, m: u16, pt: bool) -> String {
    if pt {
        format!("{:02}:{:02}", h, m)
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{}:{:02}", h12, m)
    }
}

fn days_in_month(year: u16, month0: usize) -> i32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month0.min(11)]
}

/// Weekday column (0 = Sunday) of the 1st of a month, given today's weekday and day of month.
fn first_weekday(dow_today: i32, day_today: i32) -> i32 {
    (dow_today - (day_today - 1)).rem_euclid(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_formats() {
        assert_eq!(clock_text(0, 5, false), "12:05");
        assert_eq!(clock_text(13, 30, false), "1:30");
        assert_eq!(clock_text(12, 0, false), "12:00");
        assert_eq!(clock_text(7, 5, true), "07:05");
        assert_eq!(clock_text(23, 59, true), "23:59");
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2024, 1), 29);
        assert_eq!(days_in_month(2025, 1), 28);
        assert_eq!(days_in_month(2100, 1), 28);
        assert_eq!(days_in_month(2000, 1), 29);
        assert_eq!(days_in_month(2025, 3), 30);
        assert_eq!(days_in_month(2025, 11), 31);
    }

    #[test]
    fn first_weekday_wraps() {
        // 2026-12-10 is a Thursday (4); Dec 1 2026 is a Tuesday (2).
        assert_eq!(first_weekday(4, 10), 2);
        assert_eq!(first_weekday(0, 1), 0);
        assert_eq!(first_weekday(1, 31), 6);
    }
}
