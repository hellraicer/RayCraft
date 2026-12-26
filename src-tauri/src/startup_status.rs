//! RayCraft: the real startup progress, read by the splash screen.
//!
//! Each stage is set at the point in `main.rs` where that work actually
//! happens; nothing here waits or invents steps. The splash polls
//! `startup_status` and shows the current stage, the step count and the app
//! version. A failed stage keeps its message so the splash can show it and
//! stop covering other windows.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::Manager;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Backend set up, splash window built.
    Backend,
    /// Sideloaded plugin runtime and encoders registered.
    Plugins,
    /// Main window (hidden) being created.
    MainWindow,
    /// Main window exists, its webview loads the user interface.
    LoadingUi,
    /// The user interface has sent its first heartbeat.
    UiResponding,
    /// The user interface asked to be shown; the splash closes.
    Ready,
    /// Startup failed; see `error`.
    Failed,
}

impl Stage {
    fn step(self) -> u8 {
        match self {
            Stage::Backend => 1,
            Stage::Plugins => 2,
            Stage::MainWindow => 3,
            Stage::LoadingUi => 4,
            Stage::UiResponding => 5,
            Stage::Ready => 6,
            Stage::Failed => 0,
        }
    }
}

pub const STEP_COUNT: u8 = 6;

static STAGE: AtomicU8 = AtomicU8::new(1);
static ERROR: Mutex<Option<String>> = Mutex::new(None);

fn from_step(step: u8) -> Stage {
    match step {
        0 => Stage::Failed,
        2 => Stage::Plugins,
        3 => Stage::MainWindow,
        4 => Stage::LoadingUi,
        5 => Stage::UiResponding,
        6 => Stage::Ready,
        _ => Stage::Backend,
    }
}

/// Advances to `stage`. Never goes backwards and never leaves `Failed`.
pub fn set(stage: Stage) {
    let new = stage.step();
    let mut cur = STAGE.load(Ordering::Relaxed);
    loop {
        if cur == 0 || new <= cur {
            return;
        }
        match STAGE.compare_exchange(cur, new, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {
                log::info!("[startup] stage {new}/{STEP_COUNT}: {stage:?}");
                return;
            }
            Err(actual) => cur = actual,
        }
    }
}

/// Marks startup as failed. The message is shown on the splash screen.
pub fn fail(message: impl Into<String>) {
    let message = message.into();
    log::error!("[startup] failed: {message}");
    if let Ok(mut slot) = ERROR.lock() {
        *slot = Some(message);
    }
    STAGE.store(0, Ordering::Relaxed);
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub stage: Stage,
    pub step: u8,
    pub total: u8,
    pub version: String,
    pub error: Option<String>,
}

/// Polled by the splash screen.
#[tauri::command]
pub fn startup_status(app: crate::DragonFruitAppHandle) -> StartupStatus {
    // The first webview heartbeat is the earliest sign that the interface runs.
    if app
        .try_state::<crate::webview_watchdog::WebviewLiveness>()
        .is_some_and(|state| state.has_pinged())
    {
        set(Stage::UiResponding);
    }
    let stage = from_step(STAGE.load(Ordering::Relaxed));
    StartupStatus {
        stage,
        step: stage.step(),
        total: STEP_COUNT,
        version: app.package_info().version.to_string(),
        error: ERROR.lock().ok().and_then(|slot| slot.clone()),
    }
}

/// Close button on the splash after a failed start: ends the process. Does
/// nothing unless startup has actually failed.
#[tauri::command]
pub fn startup_failure_quit(app: crate::DragonFruitAppHandle) {
    if STAGE.load(Ordering::Relaxed) == 0 {
        log::info!("[startup] closed by the user after a failed start");
        app.exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_round_trip() {
        for stage in [
            Stage::Backend,
            Stage::Plugins,
            Stage::MainWindow,
            Stage::LoadingUi,
            Stage::UiResponding,
            Stage::Ready,
            Stage::Failed,
        ] {
            assert_eq!(from_step(stage.step()), stage);
        }
    }
}
