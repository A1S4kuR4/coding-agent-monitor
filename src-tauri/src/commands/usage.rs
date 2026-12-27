use tauri::{AppHandle, Emitter, Manager};

use crate::{
    tray,
    usage::{CollectionCoordinator, RefreshTrigger, UsageCollectionState},
};

pub const USAGE_STATE_UPDATED_EVENT: &str = "usage-state-updated";

/// Returns current in-memory state without starting a worker. A window reads
/// this after subscribing, so it never depends on an earlier tray event.
#[tauri::command]
pub fn get_usage_state(app: AppHandle) -> UsageCollectionState {
    app.state::<CollectionCoordinator>().current_state()
}

/// Starts or joins the process-wide stateful refresh. Both the in-progress and
/// final states use the same event and tray projection as background refreshes.
#[cfg(not(feature = "history-diagnostics"))]
#[tauri::command]
pub async fn refresh_usage_state(app: AppHandle, trigger: RefreshTrigger) -> UsageCollectionState {
    refresh_and_publish(&app, trigger)
}

#[cfg(feature = "history-diagnostics")]
#[tauri::command]
pub async fn refresh_usage_state(
    app: AppHandle,
    trigger: RefreshTrigger,
    trace_id: Option<u32>,
) -> UsageCollectionState {
    crate::history_diagnostics::refresh(trigger, trace_id, || publish_refresh(&app, trigger))
}

pub(crate) fn refresh_and_publish(
    app: &AppHandle,
    trigger: RefreshTrigger,
) -> UsageCollectionState {
    #[cfg(feature = "history-diagnostics")]
    return crate::history_diagnostics::refresh(trigger, None, || publish_refresh(app, trigger));
    #[cfg(not(feature = "history-diagnostics"))]
    publish_refresh(app, trigger)
}

fn publish_refresh(app: &AppHandle, trigger: RefreshTrigger) -> UsageCollectionState {
    let coordinator = app.state::<CollectionCoordinator>();
    coordinator.refresh(trigger, |state| publish_state(app, state))
}

fn publish_state(app: &AppHandle, state: &UsageCollectionState) {
    tray::apply_collection_state(app, state);
    let _ = app.emit(USAGE_STATE_UPDATED_EVENT, state);
}

/// Only a user history action calls this command. Collection stays off the UI
/// runtime; errors expose a stable safe category only.
#[cfg(not(feature = "history-diagnostics"))]
#[tauri::command]
pub async fn get_usage_history(days: u8) -> Result<crate::usage::HistoryUsage, &'static str> {
    if days != 7 && days != 30 {
        return Err("invalidRange");
    }
    tauri::async_runtime::spawn_blocking(move || history(days))
        .await
        .map_err(|_| "failed")?
}

#[cfg(feature = "history-diagnostics")]
#[tauri::command]
pub async fn get_usage_history(
    days: u8,
    trace_id: Option<u32>,
) -> Result<crate::usage::HistoryUsage, &'static str> {
    use crate::history_diagnostics as diag;
    if days != 7 && days != 30 {
        return Err("invalidRange");
    }
    let request = diag::Request::new(days, trace_id);
    {
        let _guard = request.enter();
        diag::mark("request");
    }
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let _guard = request.enter();
        diag::pause("schedule");
        diag::stage("schedule", request.elapsed());
        let result = history(days);
        diag::finish(result.is_ok());
        result
    })
    .await;
    let _guard = request.enter();
    if outcome.is_err() {
        diag::finish(false);
    }
    diag::stage("command_return", request.elapsed());
    outcome.unwrap_or(Err("failed"))
}

fn history(days: u8) -> Result<crate::usage::HistoryUsage, &'static str> {
    let scope = measure!("scope", crate::usage::UsageScope::current(days));
    crate::collector::worker_runner::collect_history_for_scope(&scope).map_err(|_| "failed")
}
