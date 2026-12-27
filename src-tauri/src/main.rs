// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Internal collector-worker entry (Phase 3): must be recognized BEFORE any
    // Tauri, single-instance, window, tray, app-database, refresh or sidecar
    // initialization. The worker flag is undocumented and internal; when it is
    // present the process NEVER reaches any parent-path code that could spawn
    // another worker, so recursion is impossible by construction. The
    // single-instance guard (T05) runs strictly after this check, so internal
    // collector workers are never intercepted and can always coexist with the
    // main instance and with each other.
    if coding_agent_monitor_lib::collector::worker::is_worker_invocation() {
        std::process::exit(coding_agent_monitor_lib::collector::worker::run_worker_stdio());
    }
    // Fail closed on a diagnostic invocation against an ordinary binary.
    // It must never open the user's application or signal the live instance.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--cam-history-diagnostics")
    {
        #[cfg(feature = "history-diagnostics")]
        std::process::exit(coding_agent_monitor_lib::history_diagnostics::run_cli());
        #[cfg(not(feature = "history-diagnostics"))]
        std::process::exit(64);
    }
    // Single main-instance guard (T05): a duplicate launch signals the running
    // instance to show its dashboard and exits without touching any UI, tray
    // or database state.
    if !coding_agent_monitor_lib::single_instance::claim_main_instance() {
        return;
    }
    coding_agent_monitor_lib::run()
}
