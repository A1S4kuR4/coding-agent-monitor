//! Local timing only. No raw requests, replies, errors, filenames or stderr leave here.
//! Activated by the history-diagnostics build feature AND an explicit session flag.
use crate::collector::{protocol::DataSourceV1, snapshot_protocol::AgentSpecV1, AgentKind};
use crate::usage::{CollectionCoordinator, RefreshOutcome, RefreshTrigger};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static ENABLED: OnceLock<bool> = OnceLock::new();
static BATCH: AtomicU32 = AtomicU32::new(1);
static BACKGROUND: AtomicU32 = AtomicU32::new(1);
static EVENTS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var("CAM_HISTORY_DIAGNOSTICS").as_deref() == Ok("1"))
}

#[derive(Clone, Copy)]
pub(crate) struct Request {
    id: u32,
    days: u8,
    started: Instant,
    batch: u32,
}

thread_local! {
    // Installed only while on a synchronous collection stack, never across await.
    static CURRENT: Cell<Option<Request>> = const { Cell::new(None) };
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    trace_id: u32,
    days: u8,
    batch_id: u32,
    stage: &'static str,
    at_us: u128,
    us: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<usize>,
}

impl Request {
    pub(crate) fn new(days: u8, id: Option<u32>) -> Self {
        Self {
            id: id.unwrap_or_else(|| BACKGROUND.fetch_add(1, Ordering::Relaxed) | 0x8000_0000),
            days,
            started: Instant::now(),
            batch: 0,
        }
    }

    pub(crate) fn enter(self) -> Guard {
        Guard(CURRENT.replace(enabled().then_some(self)))
    }

    pub(crate) fn elapsed(self) -> Duration {
        self.started.elapsed()
    }

    fn emit(self, stage: &'static str, duration: Duration, source: Option<usize>) {
        // Hard session cap, including concurrent commands. Emit a single line
        // under the stream lock. Broken diagnostic pipes do not fail a query.
        if EVENTS.fetch_add(1, Ordering::Relaxed) >= 8192 {
            return;
        }
        let event = Event {
            trace_id: self.id,
            days: self.days,
            batch_id: self.batch,
            stage,
            at_us: self.elapsed().as_micros(),
            us: duration.as_micros(),
            source,
        };
        if let Ok(mut line) = serde_json::to_vec(&event) {
            line.push(b'\n');
            let _ = std::io::stderr().lock().write_all(&line);
        }
    }
}

pub(crate) struct Guard(Option<Request>);
impl Drop for Guard {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

pub(crate) fn stage(label: &'static str, duration: Duration) {
    if let Some(req) = CURRENT.get() {
        req.emit(label, duration, None);
    }
}

pub(crate) fn mark(label: &'static str) {
    stage(label, Duration::ZERO);
}

pub(crate) fn finish(success: bool) {
    if let Some(req) = CURRENT.get() {
        stage(if success { "complete" } else { "failed" }, req.elapsed());
    }
}

pub(crate) fn new_batch() -> u32 {
    BATCH.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn link(id: u32, label: &'static str) {
    if let Some(mut req) = CURRENT.get() {
        req.batch = id;
        CURRENT.set(Some(req));
        mark(label);
    }
}

pub(crate) struct Timer(&'static str, Instant);
impl Timer {
    pub(crate) fn start(label: &'static str) -> Self {
        Self(label, Instant::now())
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        stage(self.0, self.1.elapsed());
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerMark<'a> {
    cam_worker_segment: &'a str,
    micros_from_main: u64,
}

// Parse only trusted labels and bounded monotonically increasing times.
// Never interpolate a child-supplied string into a diagnostic.
fn parse_mark(line: &[u8], prev: u64) -> Option<(&'static str, Option<usize>, u64)> {
    if line.len() > 192 {
        return None;
    }
    let mark: WorkerMark<'_> = serde_json::from_slice(line).ok()?;
    let micros = mark.micros_from_main;
    if !(prev..=180_000_000).contains(&micros) {
        return None;
    }
    let (stage, source) = match mark.cam_worker_segment {
        "main" => ("worker_main", None),
        "stdin_read" => ("worker_read", None),
        "request_parse" => ("worker_parse", None),
        "injected" => ("worker_injected", None),
        "serialize" => ("worker_serialize", None),
        "write_done" => ("worker_write", None),
        name => {
            let (label, id) = if let Some(id) = name.strip_prefix("collect_done_") {
                ("source_collect", id)
            } else {
                ("source_convert", name.strip_prefix("convert_done_")?)
            };
            let index = AgentKind::ALL.iter().position(|kind| kind.id() == id)?;
            (label, Some(index))
        }
    };
    Some((stage, source, micros))
}

pub(crate) fn worker_marks(output: std::thread::Result<(Vec<u8>, bool)>) {
    let Some(req) = CURRENT.get() else { return };
    let Ok((bytes, false)) = output else {
        return mark("worker_marks_missing");
    };
    let mut prev = 0;
    let mut finished = false;
    for line in bytes.split(|&b| b == b'\n').filter(|line| !line.is_empty()) {
        let Some((label, index, micros)) = parse_mark(line, prev) else {
            mark("worker_marks_invalid");
            return;
        };
        req.emit(label, Duration::from_micros(micros - prev), index);
        prev = micros;
        finished = label == "worker_write";
    }
    if !finished {
        mark("worker_marks_missing");
    }
}

pub(crate) fn refresh(
    trigger: RefreshTrigger,
    id: Option<u32>,
    run: impl FnOnce() -> crate::usage::UsageCollectionState,
) -> crate::usage::UsageCollectionState {
    let _guard = Request::new(7, id).enter();
    mark(match trigger {
        RefreshTrigger::Manual => "manual",
        RefreshTrigger::Focus => "focus",
        RefreshTrigger::Startup => "startup",
        RefreshTrigger::Tray => "tray",
        RefreshTrigger::Periodic => "periodic",
        RefreshTrigger::Recovery => "recovery",
    });
    let result = run();
    finish(
        result
            .last_attempt
            .as_ref()
            .is_some_and(|attempt| attempt.outcome == RefreshOutcome::Succeeded),
    );
    result
}

// The command-line runner opts into synthetic roots or explicit read-only
// local discovery. It never initializes Tauri, a window, preferences or stores.
static SANDBOX: OnceLock<Vec<AgentSpecV1>> = OnceLock::new();
static INJECT: OnceLock<(String, Duration)> = OnceLock::new();

pub(crate) fn sandbox() -> Option<&'static Vec<AgentSpecV1>> {
    SANDBOX.get()
}

pub(crate) fn pause(stage: &str) {
    if let Some((name, delay)) = INJECT.get() {
        if name == stage {
            std::thread::sleep(*delay);
        }
    }
}

pub(crate) fn configure_worker(command: &mut std::process::Command) {
    if CURRENT.get().is_some() {
        command.env("CAM_WORKER_SEGMENT_LOG", "1");
        command.env_remove("CAM_HISTORY_INJECT_MS");
        if let Some((name, delay)) = INJECT.get() {
            if name == "worker" {
                command.env("CAM_HISTORY_INJECT_MS", delay.as_millis().to_string());
            }
        }
    }
}

fn configure_sources() -> Option<()> {
    let root = std::env::var_os("CAM_HISTORY_DIAGNOSTICS_SANDBOX");
    let local = std::env::var("CAM_HISTORY_DIAGNOSTICS_ALLOW_LOCAL").as_deref() == Ok("1");
    let injection = std::env::var_os("CAM_HISTORY_DIAGNOSTICS_DELAY");
    if local {
        return (root.is_none() && injection.is_none()).then_some(());
    }
    let root = std::path::PathBuf::from(root?);
    if !root.is_absolute() || !root.is_dir() || root.parent().is_none() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let mut specs = Vec::new();
    for kind in AgentKind::ALL {
        let path = root.join(kind.id());
        let mut roots = Vec::new();
        if path.try_exists().ok()? {
            let path = path.canonicalize().ok()?;
            if !path.starts_with(&root) || !path.is_dir() {
                return None;
            }
            roots.push(path.to_str()?.to_owned());
        }
        specs.push(AgentSpecV1 {
            agent: kind.id().to_owned(),
            source: DataSourceV1::Paths { roots },
        });
    }
    if let Some(delay) = injection {
        let (stage, ms) = delay.to_str()?.split_once(':')?;
        let ms = ms.parse::<u64>().ok()?;
        if !matches!(stage, "schedule" | "worker" | "normalize") || ms > 60_000 {
            return None;
        }
        INJECT
            .set((stage.to_owned(), Duration::from_millis(ms)))
            .ok()?;
    }
    SANDBOX.set(specs).ok()
}

fn step(item: &str) -> Option<(u8, Duration)> {
    let (kind, ms) = item.split_once('@').unwrap_or((item, "0"));
    let days = match kind {
        "7" => 7,
        "30" => 30,
        "pause" => 0,
        _ => return None,
    };
    let ms = ms.parse::<u64>().ok()?;
    (ms <= 60_000).then(|| (days, Duration::from_millis(ms)))
}

/// A comma joins successive waves. A plus joins concurrent starts inside a
/// wave, optionally delayed in milliseconds (7+30@100,30,pause@2100,30).
pub fn run_cli() -> i32 {
    let Some(script) = std::env::args_os()
        .nth(2)
        .and_then(|s| s.into_string().ok())
    else {
        return 64;
    };
    if script == "--check" {
        return 0;
    }
    if !enabled() || script.len() > 512 || configure_sources().is_none() {
        return 64;
    }
    std::panic::set_hook(Box::new(|_| {}));
    let summary = CollectionCoordinator::new();
    let mut id = 0u32;
    let mut failed = false;
    for wave in script.split(',') {
        let Some(steps) = wave.split('+').map(step).collect::<Option<Vec<_>>>() else {
            return 64;
        };
        if steps.len() > 8 {
            return 64;
        }
        std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            let coordinator = &summary;
            for (days, delay) in steps {
                id += 1;
                let trace_id = Some(id);
                jobs.push(scope.spawn(move || {
                    std::thread::sleep(delay);
                    match days {
                        7 => refresh(RefreshTrigger::Manual, trace_id, || {
                            coordinator.refresh(RefreshTrigger::Manual, |_| {})
                        })
                        .last_attempt
                        .is_some_and(|attempt| attempt.outcome == RefreshOutcome::Succeeded),
                        30 => tauri::async_runtime::block_on(
                            crate::commands::usage::get_usage_history(30, trace_id),
                        )
                        .is_ok(),
                        _ => true,
                    }
                }));
            }
            for job in jobs {
                failed |= !job.join().unwrap_or(false);
            }
        });
    }
    i32::from(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_accept_only_fixed_labels_numbers_and_registry_indices() {
        let valid = br#"{"cam_worker_segment":"collect_done_codex","micros_from_main":453}"#;
        assert_eq!(
            parse_mark(valid, 31),
            Some(("source_collect", Some(1), 453))
        );
        assert!(parse_mark(valid, 454).is_none());
        for bad in [
            r#"{"cam_worker_segment":"collect_done_PRIVATE","micros_from_main":123}"#,
            r#"{"cam_worker_segment":"serialize","micros_from_main":123,"private":"PRIVATE"}"#,
            r#"{"cam_worker_segment":"serialize","micros_from_main":123"#,
            r#"{"cam_worker_segment":"serialize","micros_from_main":18446744073709551615}"#,
            "PRIVATE",
        ] {
            assert!(parse_mark(bad.as_bytes(), 0).is_none());
        }
    }

    #[test]
    fn scripted_delays_are_bounded() {
        assert_eq!(step("30@100"), Some((30, Duration::from_millis(100))));
        assert!(step("30@60001").is_none());
        assert!(step("2").is_none());
    }
}
