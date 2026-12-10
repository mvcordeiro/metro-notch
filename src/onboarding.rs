//! First-run welcome tour: opens the island on page 8 shortly after startup until finished.
use std::time::Duration;

use slint::ComponentHandle;

use crate::shell::Shell;
use crate::{MainWindow, Settings};

pub fn init(ui: &MainWindow, shell: &Shell) {
    if ui.global::<Settings>().get_onboarded() {
        return;
    }
    let shell = shell.clone();
    slint::Timer::single_shot(Duration::from_millis(600), move || shell.open(Some(8)));
}
