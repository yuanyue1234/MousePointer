use gpui_kit::{App, WeakEntity};
use mousepointer::{
    scheduler_runtime::{
        ApplyCompletion, PollProfile, SchedulePaths, SchedulerRuntime, SystemSchedulerClock,
        TickOutcome,
    },
    windows::{active_cursor_scheme, apply_library_scheme, input_state},
};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex},
};

use crate::LibraryView;

pub fn run(cx: &App, view: WeakEntity<LibraryView>, gate: Arc<Mutex<()>>, background: bool) {
    let Ok(paths) = SchedulePaths::default_from_env() else {
        return;
    };
    let library = paths.scheme_library.clone();
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let mut runtime = SchedulerRuntime::new(paths);
        let clock = SystemSchedulerClock::new();
        let profile = if background {
            PollProfile::Background
        } else {
            PollProfile::TrayOrGui
        };
        loop {
            let config = runtime.cache_mut().load(&clock, false);
            let interval = config.recommended_poll_interval(profile);
            if !config.is_empty() {
                let inputs = config.has_input_mode();
                let library = library.clone();
                let gate = gate.clone();
                let check_clock = clock.clone();
                let worker = executor.spawn(async move {
                    let changed = if let Ok(_guard) = gate.try_lock() {
                        let result = runtime.tick(
                            &check_clock,
                            inputs.then(input_state),
                            |len| RandomState::new().hash_one(len) as usize % len.max(1),
                            |key| apply_library_scheme(&library, key, false),
                        );
                        matches!(
                            result,
                            TickOutcome::Completed(ApplyCompletion::Applied { .. })
                        )
                    } else {
                        false
                    };
                    (runtime, changed)
                });
                let (returned, changed) = worker.await;
                runtime = returned;
                if changed
                    && view
                        .update(cx, |view, cx| {
                            view.active = active_cursor_scheme().ok();
                            cx.notify();
                        })
                        .is_err()
                {
                    break;
                }
            }
            executor.timer(interval).await;
        }
    })
    .detach();
}
