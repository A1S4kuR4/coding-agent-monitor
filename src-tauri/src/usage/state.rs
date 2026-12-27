use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use jiff::{tz::TimeZone, Timestamp};
use serde::{Deserialize, Serialize};

use crate::{collector::worker_runner, error::AppError};

use super::snapshot_store::{NoopSnapshotStore, SnapshotStore};
use super::UsageSummary;

/// The tray refreshes every five minutes. Ten minutes leaves room for one
/// delayed/failed cycle without labelling normally refreshed data as stale.
pub const STALE_AFTER: Duration = Duration::from_secs(10 * 60);
const RESULT_FRESH_FOR: Duration = worker_runner::RESULT_FRESH_FOR;
const WINDOW_DAYS: u8 = 7;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageScope {
    pub start_date: String,
    pub end_date: String,
    pub time_zone: String,
}

impl UsageScope {
    pub(crate) fn current(days: u8) -> Self {
        Self::from_reading(&SystemClock.read(), days)
    }

    fn from_reading(reading: &ClockReading, days: u8) -> Self {
        Self {
            start_date: (reading.local_date - chrono::Duration::days(i64::from(days) - 1))
                .format("%Y-%m-%d")
                .to_string(),
            end_date: reading.local_date.format("%Y-%m-%d").to_string(),
            time_zone: reading.time_zone.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefreshTrigger {
    Startup,
    Manual,
    Focus,
    Tray,
    Periodic,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefreshOutcome {
    InProgress,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefreshFailureKind {
    TimedOut,
    Cancelled,
    Failed,
}

impl RefreshFailureKind {
    fn from_error(error: &AppError) -> Self {
        match error.code.as_str() {
            "collection_timeout" => Self::TimedOut,
            "collection_cancelled" => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshAttempt {
    /// Process-local monotonic identity. `u32` is always a safe JS integer.
    pub id: u32,
    pub trigger: RefreshTrigger,
    pub scope: UsageScope,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub outcome: RefreshOutcome,
    pub failure: Option<RefreshFailureKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub scope: UsageScope,
    pub summary: UsageSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FreshnessStatus {
    Fresh,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FreshnessReason {
    Current,
    NoSnapshot,
    Expired,
    DateChanged,
    TimeZoneChanged,
    ClockSkew,
    InvalidTimestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreshnessInfo {
    pub status: FreshnessStatus,
    pub reason: FreshnessReason,
    pub checked_at: String,
    pub current_date: String,
    pub current_time_zone: String,
    pub stale_after_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageCollectionState {
    /// Process-local monotonic transition number. `u32` is a JS-safe integer.
    pub revision: u32,
    pub refreshing: bool,
    pub snapshot: Option<UsageSnapshot>,
    pub last_attempt: Option<RefreshAttempt>,
    pub freshness: FreshnessInfo,
}

#[derive(Debug, Clone)]
struct ClockReading {
    now_utc: DateTime<Utc>,
    local_date: NaiveDate,
    time_zone: String,
}

trait StateClock: Send + Sync {
    fn read(&self) -> ClockReading;
}

struct SystemClock;

impl StateClock for SystemClock {
    fn read(&self) -> ClockReading {
        ClockReading::at(Timestamp::now(), TimeZone::system())
    }
}

impl ClockReading {
    fn at(now: Timestamp, zone: TimeZone) -> Self {
        // Jiff may cache the system zone. Derive the calendar day from that
        // same zone so the query bounds agree with the worker's buckets.
        let date = zone.to_datetime(now).date();
        Self {
            now_utc: DateTime::from(SystemTime::from(now)),
            local_date: NaiveDate::from_ymd_opt(
                i32::from(date.year()),
                date.month() as u32,
                date.day() as u32,
            )
            .expect("Jiff calendar dates fit in chrono"),
            // Unnamed zones use the worker's existing Jiff system fallback.
            time_zone: zone.iana_name().unwrap_or("system").to_owned(),
        }
    }
}

trait UsageCollector: Send + Sync {
    fn collect(&self, scope: &UsageScope) -> Result<UsageSummary, AppError>;
}

struct ProductionCollector;

impl UsageCollector for ProductionCollector {
    fn collect(&self, scope: &UsageScope) -> Result<UsageSummary, AppError> {
        worker_runner::collect_usage_for_scope(scope)
    }
}

#[derive(Default)]
struct RuntimeState {
    revision: u32,
    next_attempt_id: u32,
    refreshing: bool,
    snapshot: Option<UsageSnapshot>,
    last_attempt: Option<RefreshAttempt>,
    last_finished_at: Option<DateTime<Utc>>,
}

/// One in-memory source of truth for command, event, dashboard and tray state.
/// The coordinator additionally owns the cross-restart last-success cache
/// (T06): a successful refresh persists the new snapshot, and startup can
/// restore the previous one without rewriting any of its timestamps.
pub struct CollectionCoordinator {
    runtime: Mutex<RuntimeState>,
    refresh_lock: Mutex<()>,
    clock: Arc<dyn StateClock>,
    collector: Arc<dyn UsageCollector>,
    store: Arc<dyn SnapshotStore>,
}

impl Default for CollectionCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl CollectionCoordinator {
    /// Filesystem-free constructor. The app setup wires the production
    /// [`super::snapshot_store::FileSnapshotStore`] through [`Self::with_store`]
    /// before any command or refresh can run.
    pub fn new() -> Self {
        Self::with_store(Arc::new(NoopSnapshotStore))
    }

    /// Production constructor with the cross-restart cache store.
    pub fn with_store(store: Arc<dyn SnapshotStore>) -> Self {
        Self {
            runtime: Mutex::new(RuntimeState::default()),
            refresh_lock: Mutex::new(()),
            clock: Arc::new(SystemClock),
            collector: Arc::new(ProductionCollector),
            store,
        }
    }

    /// Restores the persisted last-success snapshot (T06) into the empty
    /// runtime state so a restart can display the previous data immediately,
    /// before the first background refresh completes. The stored
    /// `collected_at`, data dates and time zone are never rewritten: every
    /// read recomputes freshness against the current clock, so a restored
    /// cache surfaces as stale/unknown under its original date exactly like
    /// the equivalent in-memory snapshot would. A missing, corrupt or
    /// unknown-version cache is simply "no cache" and never blocks startup.
    pub fn restore_from_store(&self) {
        let mut runtime = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if runtime.snapshot.is_some() || runtime.refreshing {
            return;
        }
        if let Some(snapshot) = self.store.load() {
            runtime.revision = runtime.revision.saturating_add(1);
            runtime.snapshot = Some(snapshot);
        }
    }

    pub fn current_state(&self) -> UsageCollectionState {
        let reading = self.clock.read();
        let runtime = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state_from_runtime(&runtime, &reading)
    }

    /// Starts or joins the one stateful refresh flight. Every transition is
    /// published through `on_change`; callers joining a flight receive the
    /// final shared state and never create a second attempt.
    pub fn refresh<F>(&self, trigger: RefreshTrigger, on_change: F) -> UsageCollectionState
    where
        F: Fn(&UsageCollectionState),
    {
        // Keep one writer through recovery, persistence and tray publication.
        // Readers only take the runtime lock and never wait on disk I/O.
        let _flight = measure!(
            "summary_lock",
            self.refresh_lock.lock().unwrap_or_else(|p| p.into_inner())
        );
        let mut requested_trigger = trigger;
        // A date/time-zone change during collection gets one immediate bounded
        // recovery pass. This covers midnight and sleep resume without polling.
        for pass in 0..2 {
            let (attempt_id, scope, started_state) = {
                let mut runtime = self
                    .runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());

                let reading = self.clock.read();
                let scope = measure!("scope", UsageScope::from_reading(&reading, WINDOW_DAYS));
                if pass == 0 && cached_state_is_fresh(&runtime, &reading, &scope) {
                    #[cfg(feature = "history-diagnostics")]
                    crate::history_diagnostics::mark("summary_cached");
                    return state_from_runtime(&runtime, &reading);
                }

                runtime.next_attempt_id = runtime.next_attempt_id.saturating_add(1);
                runtime.revision = runtime.revision.saturating_add(1);
                runtime.refreshing = true;
                let attempt_id = runtime.next_attempt_id;
                runtime.last_attempt = Some(RefreshAttempt {
                    id: attempt_id,
                    trigger: requested_trigger,
                    scope: scope.clone(),
                    started_at: timestamp(reading.now_utc),
                    finished_at: None,
                    outcome: RefreshOutcome::InProgress,
                    failure: None,
                });
                (attempt_id, scope, state_from_runtime(&runtime, &reading))
            };
            on_change(&started_state);

            let result = self.collector.collect(&scope);
            let finished = self.clock.read();
            let finished_scope = UsageScope::from_reading(&finished, WINDOW_DAYS);
            if pass == 0 && scope != finished_scope {
                requested_trigger = RefreshTrigger::Recovery;
                continue;
            }
            let mut persisted: Option<UsageSnapshot> = None;
            let final_state = {
                let mut runtime = self
                    .runtime
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                runtime.refreshing = false;
                runtime.revision = runtime.revision.saturating_add(1);
                runtime.last_finished_at = Some(finished.now_utc);

                let mut failure = None;
                match result {
                    Ok(summary) if summary.today.date == scope.end_date => {
                        let candidate = UsageSnapshot {
                            scope: scope.clone(),
                            summary,
                        };
                        if should_replace_snapshot(
                            runtime.snapshot.as_ref(),
                            &candidate,
                            &finished_scope,
                            finished.now_utc,
                        ) {
                            runtime.snapshot = Some(candidate.clone());
                            persisted = Some(candidate);
                        } else {
                            failure = Some(RefreshFailureKind::Failed);
                        }
                    }
                    Ok(_) => failure = Some(RefreshFailureKind::Failed),
                    Err(error) => failure = Some(RefreshFailureKind::from_error(&error)),
                }

                if let Some(attempt) = runtime.last_attempt.as_mut() {
                    if attempt.id == attempt_id {
                        attempt.finished_at = Some(timestamp(finished.now_utc));
                        attempt.outcome = if failure.is_some() {
                            RefreshOutcome::Failed
                        } else {
                            RefreshOutcome::Succeeded
                        };
                        attempt.failure = failure;
                    }
                }
                state_from_runtime(&runtime, &finished)
            };
            // Persist outside the state lock (T06): a slow disk never blocks
            // readers, and a storage failure cannot touch the in-memory
            // success. Only a replaced snapshot is saved, so a failed or
            // superseded collection never overwrites the last success.
            if let Some(snapshot) = persisted {
                let _ = self.store.save(&snapshot);
            }
            on_change(&final_state);

            return final_state;
        }
        unreachable!("bounded refresh loop always returns")
    }

    #[cfg(test)]
    fn with_dependencies(clock: Arc<dyn StateClock>, collector: Arc<dyn UsageCollector>) -> Self {
        Self::with_parts(clock, collector, Arc::new(NoopSnapshotStore))
    }

    #[cfg(test)]
    fn with_parts(
        clock: Arc<dyn StateClock>,
        collector: Arc<dyn UsageCollector>,
        store: Arc<dyn SnapshotStore>,
    ) -> Self {
        Self {
            runtime: Mutex::new(RuntimeState::default()),
            refresh_lock: Mutex::new(()),
            clock,
            collector,
            store,
        }
    }
}

fn cached_state_is_fresh(
    runtime: &RuntimeState,
    reading: &ClockReading,
    scope: &UsageScope,
) -> bool {
    let Some(finished) = runtime.last_finished_at else {
        return false;
    };
    let Some(attempt) = runtime.last_attempt.as_ref() else {
        return false;
    };
    attempt.scope == *scope
        && reading
            .now_utc
            .signed_duration_since(finished)
            .to_std()
            .is_ok_and(|age| age < RESULT_FRESH_FOR)
}

fn should_replace_snapshot(
    current: Option<&UsageSnapshot>,
    candidate: &UsageSnapshot,
    current_scope: &UsageScope,
    now: DateTime<Utc>,
) -> bool {
    // Local dates can go backwards on a westward zone change. Only compare
    // collection times within a scope, allowing recovery from a future cache.
    if candidate.scope != *current_scope {
        return false;
    }
    let Ok(incoming) = DateTime::parse_from_rfc3339(&candidate.summary.collected_at) else {
        return false;
    };
    let Some(previous) = current
        .filter(|s| s.scope == *current_scope)
        .and_then(|s| DateTime::parse_from_rfc3339(&s.summary.collected_at).ok())
    else {
        return true;
    };
    previous > now || incoming >= previous
}

fn state_from_runtime(runtime: &RuntimeState, reading: &ClockReading) -> UsageCollectionState {
    UsageCollectionState {
        revision: runtime.revision,
        refreshing: runtime.refreshing,
        snapshot: runtime.snapshot.clone(),
        last_attempt: runtime.last_attempt.clone(),
        freshness: freshness(runtime.snapshot.as_ref(), reading),
    }
}

fn freshness(snapshot: Option<&UsageSnapshot>, reading: &ClockReading) -> FreshnessInfo {
    let (status, reason) = match snapshot {
        None => (FreshnessStatus::Unknown, FreshnessReason::NoSnapshot),
        Some(snapshot) if snapshot.scope.time_zone != reading.time_zone => {
            (FreshnessStatus::Stale, FreshnessReason::TimeZoneChanged)
        }
        Some(snapshot)
            if snapshot.scope.end_date != reading.local_date.format("%Y-%m-%d").to_string() =>
        {
            (FreshnessStatus::Stale, FreshnessReason::DateChanged)
        }
        Some(snapshot) => match DateTime::parse_from_rfc3339(&snapshot.summary.collected_at) {
            Err(_) => (FreshnessStatus::Unknown, FreshnessReason::InvalidTimestamp),
            Ok(collected_at) => {
                let collected_at = collected_at.with_timezone(&Utc);
                let age = reading.now_utc.signed_duration_since(collected_at);
                if age < chrono::Duration::zero() {
                    (FreshnessStatus::Unknown, FreshnessReason::ClockSkew)
                } else if age.to_std().is_ok_and(|value| value > STALE_AFTER) {
                    (FreshnessStatus::Stale, FreshnessReason::Expired)
                } else {
                    (FreshnessStatus::Fresh, FreshnessReason::Current)
                }
            }
        },
    };
    FreshnessInfo {
        status,
        reason,
        checked_at: timestamp(reading.now_utc),
        current_date: reading.local_date.format("%Y-%m-%d").to_string(),
        current_time_zone: reading.time_zone.clone(),
        stale_after_seconds: STALE_AFTER.as_secs() as u32,
    }
}

fn timestamp(value: DateTime<Utc>) -> String {
    // Fixed precision keeps lexical comparison in the TypeScript reducer
    // chronological when two reads share one transition revision.
    value.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Condvar;

    use super::*;
    use crate::usage::{CoverageInfo, DailyUsage, TokenBreakdown};

    struct FakeClock(Mutex<ClockReading>);

    impl FakeClock {
        fn new(now: &str, date: &str, zone: &str) -> Self {
            Self(Mutex::new(ClockReading {
                now_utc: DateTime::parse_from_rfc3339(now)
                    .unwrap()
                    .with_timezone(&Utc),
                local_date: NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap(),
                time_zone: zone.to_string(),
            }))
        }

        fn set(&self, now: &str, date: &str, zone: &str) {
            *self.0.lock().unwrap() = ClockReading {
                now_utc: DateTime::parse_from_rfc3339(now)
                    .unwrap()
                    .with_timezone(&Utc),
                local_date: NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap(),
                time_zone: zone.to_string(),
            };
        }
    }

    impl StateClock for FakeClock {
        fn read(&self) -> ClockReading {
            self.0.lock().unwrap().clone()
        }
    }

    struct FakeCollector {
        calls: AtomicUsize,
        results: Mutex<VecDeque<Result<UsageSummary, AppError>>>,
    }

    impl FakeCollector {
        fn new(results: Vec<Result<UsageSummary, AppError>>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                results: Mutex::new(results.into()),
            }
        }
    }

    impl UsageCollector for FakeCollector {
        fn collect(&self, _scope: &UsageScope) -> Result<UsageSummary, AppError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.results.lock().unwrap().pop_front().unwrap()
        }
    }

    fn summary(date: &str, collected_at: &str, total: u64) -> UsageSummary {
        let day = DailyUsage {
            date: date.to_string(),
            total_tokens: total,
            token_breakdown: TokenBreakdown {
                input_tokens: total,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                reasoning_tokens: 0,
                unclassified_tokens: 0,
            },
            estimated_cost_usd: None,
            cost_unknown_reason: None,
            known_cost_usd: None,
            priced_token_share: None,
            missing_pricing_models: vec![],
            cache_read_share: None,
            agents: vec![],
        };
        UsageSummary {
            collected_at: collected_at.to_string(),
            today: day.clone(),
            last7_days: vec![day],
            coverage: CoverageInfo::complete(),
        }
    }

    #[test]
    fn first_failure_is_safe_and_retry_success_recovers() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![
            Err(AppError::filesystem("C:\\secret\\record.json".into())),
            Ok(summary("2026-09-06", "2026-09-06T04:00:03Z", 42)),
        ]));
        let coordinator = CollectionCoordinator::with_dependencies(clock.clone(), collector);

        let failed = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert!(failed.snapshot.is_none());
        assert_eq!(
            failed.last_attempt.as_ref().unwrap().failure,
            Some(RefreshFailureKind::Failed)
        );
        assert!(!serde_json::to_string(&failed).unwrap().contains("secret"));

        clock.set("2026-09-06T04:00:03Z", "2026-09-06", "Asia/Shanghai");
        let recovered = coordinator.refresh(RefreshTrigger::Manual, |_| {});
        assert_eq!(recovered.snapshot.unwrap().summary.today.total_tokens, 42);
        assert_eq!(recovered.freshness.status, FreshnessStatus::Fresh);
        assert_eq!(
            recovered.last_attempt.unwrap().outcome,
            RefreshOutcome::Succeeded
        );
    }

    #[test]
    fn failure_keeps_recent_success_without_calling_it_stale() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![
            Ok(summary("2026-09-06", "2026-09-06T04:00:00Z", 10)),
            Err(AppError::filesystem("hidden".into())),
        ]));
        let coordinator = CollectionCoordinator::with_dependencies(clock.clone(), collector);
        coordinator.refresh(RefreshTrigger::Startup, |_| {});
        clock.set("2026-09-06T04:05:00Z", "2026-09-06", "Asia/Shanghai");
        let failed = coordinator.refresh(RefreshTrigger::Periodic, |_| {});

        assert_eq!(failed.snapshot.unwrap().summary.today.total_tokens, 10);
        assert_eq!(failed.freshness.status, FreshnessStatus::Fresh);
        assert_eq!(failed.last_attempt.unwrap().outcome, RefreshOutcome::Failed);
    }

    #[test]
    fn ten_minute_threshold_and_cross_day_are_distinct() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
            10,
        ))]));
        let coordinator = CollectionCoordinator::with_dependencies(clock.clone(), collector);
        coordinator.refresh(RefreshTrigger::Startup, |_| {});

        clock.set("2026-09-06T04:10:00Z", "2026-09-06", "Asia/Shanghai");
        assert_eq!(
            coordinator.current_state().freshness.status,
            FreshnessStatus::Fresh
        );
        clock.set("2026-09-06T04:10:01Z", "2026-09-06", "Asia/Shanghai");
        assert_eq!(
            coordinator.current_state().freshness.reason,
            FreshnessReason::Expired
        );
        clock.set("2026-09-06T16:00:01Z", "2026-09-07", "Asia/Shanghai");
        assert_eq!(
            coordinator.current_state().freshness.reason,
            FreshnessReason::DateChanged
        );
    }

    #[test]
    fn date_change_during_collection_triggers_one_recovery_attempt() {
        struct MidnightCollector {
            clock: Arc<FakeClock>,
            calls: AtomicUsize,
        }
        impl UsageCollector for MidnightCollector {
            fn collect(&self, scope: &UsageScope) -> Result<UsageSummary, AppError> {
                let call = self.calls.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    self.clock
                        .set("2026-09-06T16:00:01Z", "2026-09-07", "Asia/Shanghai");
                }
                Ok(summary(
                    &scope.end_date,
                    if call == 0 {
                        "2026-09-06T16:00:00Z"
                    } else {
                        "2026-09-06T16:00:01Z"
                    },
                    call as u64 + 1,
                ))
            }
        }

        let clock = Arc::new(FakeClock::new(
            "2026-09-06T15:59:59Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(MidnightCollector {
            clock: clock.clone(),
            calls: AtomicUsize::new(0),
        });
        let coordinator = CollectionCoordinator::with_dependencies(clock, collector.clone());
        let state = coordinator.refresh(RefreshTrigger::Periodic, |_| {});

        assert_eq!(collector.calls.load(Ordering::SeqCst), 2);
        assert_eq!(state.snapshot.unwrap().scope.end_date, "2026-09-07");
        assert_eq!(
            state.last_attempt.unwrap().trigger,
            RefreshTrigger::Recovery
        );
    }

    #[test]
    fn short_failure_backoff_does_not_relabel_an_attempt_or_success() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
            10,
        ))]));
        let coordinator =
            CollectionCoordinator::with_dependencies(clock.clone(), collector.clone());
        let first = coordinator.refresh(RefreshTrigger::Manual, |_| {});
        clock.set("2026-09-06T04:00:01Z", "2026-09-06", "Asia/Shanghai");
        let second = coordinator.refresh(RefreshTrigger::Focus, |_| {});

        assert_eq!(collector.calls.load(Ordering::SeqCst), 1);
        assert_eq!(second.revision, first.revision);
        assert_eq!(
            second.snapshot.unwrap().summary.collected_at,
            "2026-09-06T04:00:00Z"
        );
    }

    #[test]
    fn concurrent_refreshes_share_one_state_attempt() {
        struct BlockingCollector {
            calls: AtomicUsize,
            started: (Mutex<bool>, Condvar),
            released: (Mutex<bool>, Condvar),
        }
        impl UsageCollector for BlockingCollector {
            fn collect(&self, _scope: &UsageScope) -> Result<UsageSummary, AppError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                *self.started.0.lock().unwrap() = true;
                self.started.1.notify_all();
                let mut released = self.released.0.lock().unwrap();
                while !*released {
                    released = self.released.1.wait(released).unwrap();
                }
                Ok(summary("2026-09-06", "2026-09-06T04:00:00Z", 10))
            }
        }

        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(BlockingCollector {
            calls: AtomicUsize::new(0),
            started: (Mutex::new(false), Condvar::new()),
            released: (Mutex::new(false), Condvar::new()),
        });
        let coordinator = Arc::new(CollectionCoordinator::with_dependencies(
            clock,
            collector.clone(),
        ));

        let first_coordinator = coordinator.clone();
        let first =
            std::thread::spawn(move || first_coordinator.refresh(RefreshTrigger::Manual, |_| {}));
        let mut started = collector.started.0.lock().unwrap();
        while !*started {
            started = collector.started.1.wait(started).unwrap();
        }
        drop(started);
        let others = [
            RefreshTrigger::Focus,
            RefreshTrigger::Tray,
            RefreshTrigger::Periodic,
        ]
        .map(|trigger| {
            let coordinator = coordinator.clone();
            std::thread::spawn(move || coordinator.refresh(trigger, |_| {}))
        });
        *collector.released.0.lock().unwrap() = true;
        collector.released.1.notify_all();

        let first = first.join().unwrap();
        for other in others {
            assert_eq!(other.join().unwrap(), first);
        }
        assert_eq!(collector.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn time_zone_change_and_future_timestamp_are_not_fresh() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
            10,
        ))]));
        let coordinator = CollectionCoordinator::with_dependencies(clock.clone(), collector);
        coordinator.refresh(RefreshTrigger::Startup, |_| {});

        clock.set("2026-09-06T04:01:00Z", "2026-09-06", "UTC");
        assert_eq!(
            coordinator.current_state().freshness.reason,
            FreshnessReason::TimeZoneChanged
        );
        clock.set("2026-09-06T03:59:59Z", "2026-09-06", "Asia/Shanghai");
        assert_eq!(
            coordinator.current_state().freshness.reason,
            FreshnessReason::ClockSkew
        );
    }

    #[test]
    fn public_state_serializes_only_camel_case_safe_fields() {
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
            10,
        ))]));
        let coordinator = CollectionCoordinator::with_dependencies(clock, collector);
        let value =
            serde_json::to_value(coordinator.refresh(RefreshTrigger::Manual, |_| {})).unwrap();
        assert_eq!(value["revision"], 2);
        assert_eq!(value["lastAttempt"]["outcome"], "succeeded");
        assert_eq!(value["snapshot"]["scope"]["timeZone"], "Asia/Shanghai");
        assert_eq!(value["freshness"]["staleAfterSeconds"], 600);
        assert!(value.get("error").is_none());
    }

    #[test]
    fn older_snapshot_never_replaces_a_newer_success() {
        let current = UsageSnapshot {
            scope: UsageScope {
                start_date: "2026-09-01".into(),
                end_date: "2026-09-07".into(),
                time_zone: "UTC".into(),
            },
            summary: summary("2026-09-07", "2026-09-07T01:00:00Z", 20),
        };
        let candidate = UsageSnapshot {
            scope: UsageScope {
                start_date: "2026-08-31".into(),
                end_date: "2026-09-06".into(),
                time_zone: "Asia/Shanghai".into(),
            },
            summary: summary("2026-09-06", "2026-09-06T16:00:00Z", 10),
        };
        assert!(!should_replace_snapshot(
            Some(&current),
            &candidate,
            &current.scope,
            "2026-09-07T01:00:01Z".parse().unwrap(),
        ));
        let late = UsageSnapshot {
            scope: current.scope.clone(),
            summary: summary("2026-09-07", "2026-09-07T00:59:59Z", 9),
        };
        assert!(!should_replace_snapshot(
            Some(&current),
            &late,
            &current.scope,
            "2026-09-07T01:00:01Z".parse().unwrap(),
        ));
    }

    #[test]
    fn unnamed_zone_keeps_the_system_fallback_and_uses_its_actual_day() {
        let now = "2026-09-06T16:30:00Z".parse().unwrap();
        let unnamed = ClockReading::at(now, TimeZone::fixed(jiff::tz::offset(8)));
        let unknown = ClockReading::at(now, TimeZone::unknown());
        assert_eq!(unnamed.now_utc, unknown.now_utc);
        assert_eq!(unnamed.time_zone, "system");
        assert_eq!(unknown.time_zone, "system");
        assert_eq!(unnamed.local_date.to_string(), "2026-09-07");
        assert_eq!(unknown.local_date.to_string(), "2026-09-06");
    }

    fn isolated_dir(tag: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("cam-{tag}-{nonce}"));
        std::fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn local_midnight_buckets_match_for_seven_and_thirty_day_scopes() {
        use crate::collector::{
            ccusage::AgentCollector, AgentKind, CollectRequest, CollectWindow, Collector,
            DataSource, TimeZoneSpec,
        };
        let root = isolated_dir("midnight");
        let project = root.join("projects/test");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("session.jsonl"), concat!(
            r#"{"timestamp":"2026-09-06T15:59:59Z","requestId":"a","message":{"id":"a","model":"claude-sonnet-4-20250514","usage":{"input_tokens":100,"output_tokens":10}}}"#,
            "\n",
            r#"{"timestamp":"2026-09-06T16:00:00Z","requestId":"b","message":{"id":"b","model":"claude-sonnet-4-20250514","usage":{"input_tokens":200,"output_tokens":20}}}"#,
        )).unwrap();
        for zone in ["America/Los_Angeles", "Asia/Shanghai"] {
            let reading = ClockReading::at(
                "2026-09-06T16:30:00Z".parse().unwrap(),
                TimeZone::get(zone).unwrap(),
            );
            let [week, month] = [7, 30].map(|days| {
                let scope = UsageScope::from_reading(&reading, days);
                let window = CollectWindow::new(
                    scope.start_date.parse().unwrap(),
                    scope.end_date.parse().unwrap(),
                )
                .unwrap();
                assert_eq!(
                    (window.end_inclusive - window.start_inclusive).num_days() + 1,
                    i64::from(days)
                );
                let request = CollectRequest::new(AgentKind::Claude)
                    .with_source(DataSource::Paths(vec![root.clone()]))
                    .with_window(window)
                    .with_timezone(TimeZoneSpec(scope.time_zone));
                let result = AgentCollector::new(AgentKind::Claude)
                    .collect(&request)
                    .unwrap();
                assert!(result.diagnostics.is_empty());
                result.records
            });
            assert_eq!(week, month);
            let totals = week
                .iter()
                .map(|r| (r.date.to_string(), r.total_tokens))
                .collect::<Vec<_>>();
            if zone == "Asia/Shanghai" {
                assert_eq!(
                    totals,
                    [("2026-09-06".into(), 110), ("2026-09-07".into(), 220)]
                );
            } else {
                assert_eq!(totals, [("2026-09-06".into(), 330)]);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zone_changes_bypass_short_cache_even_when_the_date_moves_backwards_or_stays_put() {
        let samples = [
            (
                "2026-09-06T16:30:00Z",
                "Asia/Shanghai",
                "2026-09-01",
                "2026-09-07",
            ),
            (
                "2026-09-06T16:30:01Z",
                "America/Los_Angeles",
                "2026-08-31",
                "2026-09-06",
            ),
            ("2026-09-06T16:30:02Z", "UTC", "2026-08-31", "2026-09-06"),
            (
                "2026-09-06T16:30:03Z",
                "Asia/Shanghai",
                "2026-09-01",
                "2026-09-07",
            ),
        ];
        let clock = Arc::new(FakeClock::new(samples[0].0, samples[0].3, samples[0].1));
        let store = Arc::new(MemoryStore::with(None));
        let collector = Arc::new(FakeCollector::new(
            samples
                .iter()
                .enumerate()
                .map(|(i, (now, _, _, end))| Ok(summary(end, now, i as u64 + 1)))
                .collect(),
        ));
        let coordinator =
            CollectionCoordinator::with_parts(clock.clone(), collector, store.clone());
        for (i, (now, zone, start, end)) in samples.into_iter().enumerate() {
            clock.set(now, end, zone);
            let published = Mutex::new(None);
            let state = coordinator.refresh(RefreshTrigger::Manual, |state| {
                *published.lock().unwrap() = Some(state.clone());
            });
            assert_eq!(published.into_inner().unwrap().as_ref(), Some(&state));
            let attempt = state.last_attempt.unwrap();
            let snapshot = state.snapshot.unwrap();
            assert_eq!(attempt.outcome, RefreshOutcome::Succeeded);
            assert_eq!(attempt.scope, snapshot.scope);
            assert_eq!(snapshot.scope.start_date, start);
            assert_eq!(snapshot.scope.end_date, end);
            assert_eq!(snapshot.scope.time_zone, zone);
            assert_eq!(snapshot.summary.today.total_tokens, i as u64 + 1);
            assert_eq!(snapshot.summary.collected_at, now);
            assert_eq!(state.freshness.status, FreshnessStatus::Fresh);
            assert_eq!(state.freshness.reason, FreshnessReason::Current);
            assert_eq!(store.load(), Some(snapshot));
        }
    }

    #[test]
    fn zone_change_mid_refresh_recovers_once_and_never_persists_superseded_data() {
        for (failed, change_again) in [(false, false), (true, false), (false, true)] {
            let clock = Arc::new(FakeClock::new(
                "2026-09-06T16:30:00Z",
                "2026-09-07",
                "Asia/Shanghai",
            ));
            let previous = summary_scope("2026-09-07", "2026-09-06T16:29:00Z");
            let store = Arc::new(MemoryStore::with(Some(previous.clone())));
            let collector = Arc::new(FakeCollector::new(vec![
                Ok(summary("2026-09-07", "2026-09-06T16:30:01Z", 10)),
                if failed {
                    Err(AppError::filesystem("unavailable".into()))
                } else {
                    Ok(summary("2026-09-06", "2026-09-06T16:30:02Z", 20))
                },
            ]));
            let coordinator =
                CollectionCoordinator::with_parts(clock.clone(), collector.clone(), store.clone());
            coordinator.restore_from_store();
            let state = coordinator.refresh(RefreshTrigger::Periodic, |state| {
                if state.refreshing {
                    if change_again
                        && state.last_attempt.as_ref().unwrap().trigger == RefreshTrigger::Recovery
                    {
                        clock.set("2026-09-06T16:30:02Z", "2026-09-06", "UTC");
                    } else {
                        clock.set("2026-09-06T16:30:02Z", "2026-09-06", "America/Los_Angeles");
                    }
                }
            });
            assert_eq!(collector.calls.load(Ordering::SeqCst), 2);
            let attempt = state.last_attempt.unwrap();
            assert_eq!(attempt.trigger, RefreshTrigger::Recovery);
            assert_eq!(state.snapshot, store.load());
            if failed || change_again {
                assert_eq!(attempt.outcome, RefreshOutcome::Failed);
                assert_eq!(state.freshness.reason, FreshnessReason::TimeZoneChanged);
                assert_eq!(state.snapshot, Some(previous));
                assert_eq!(store.save_calls.load(Ordering::SeqCst), 0);
            } else {
                let snapshot = state.snapshot.unwrap();
                assert_eq!(attempt.outcome, RefreshOutcome::Succeeded);
                assert_eq!(snapshot.scope, attempt.scope);
                assert_eq!(snapshot.summary.today.total_tokens, 20);
                assert_eq!(state.freshness.reason, FreshnessReason::Current);
                assert_eq!(store.save_calls.load(Ordering::SeqCst), 1);
            }
        }
    }

    // --- T06: cross-restart last-success cache -------------------------------

    /// In-memory snapshot store double recording what was persisted.
    struct MemoryStore {
        contents: Mutex<Option<UsageSnapshot>>,
        save_calls: AtomicUsize,
    }

    impl MemoryStore {
        fn with(contents: Option<UsageSnapshot>) -> Self {
            Self {
                contents: Mutex::new(contents),
                save_calls: AtomicUsize::new(0),
            }
        }
    }

    impl SnapshotStore for MemoryStore {
        fn load(&self) -> Option<UsageSnapshot> {
            self.contents
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }

        fn save(&self, snapshot: &UsageSnapshot) -> std::io::Result<()> {
            self.save_calls.fetch_add(1, Ordering::SeqCst);
            *self
                .contents
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(snapshot.clone());
            Ok(())
        }
    }

    #[test]
    fn file_restore_across_zones_survives_failure_then_replaces_the_later_local_date() {
        let root = isolated_dir("zone-restore");
        let store = Arc::new(crate::usage::FileSnapshotStore::new(&root));
        let previous = summary_scope("2026-09-07", "2026-09-06T16:29:59Z");
        store.save(&previous).unwrap();
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T16:30:00Z",
            "2026-09-06",
            "America/Los_Angeles",
        ));
        let collector = Arc::new(FakeCollector::new(vec![
            Err(AppError::filesystem("offline".into())),
            Ok(summary("2026-09-06", "2026-09-06T16:30:03Z", 77)),
        ]));
        let start = || {
            let coordinator =
                CollectionCoordinator::with_parts(clock.clone(), collector.clone(), store.clone());
            coordinator.restore_from_store();
            coordinator
        };
        let coordinator = start();
        assert_eq!(
            coordinator.current_state().freshness.reason,
            FreshnessReason::TimeZoneChanged
        );
        let failed = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert_eq!(failed.last_attempt.unwrap().outcome, RefreshOutcome::Failed);
        assert_eq!(store.load(), Some(previous));
        clock.set("2026-09-06T16:30:03Z", "2026-09-06", "America/Los_Angeles");
        let success = coordinator.refresh(RefreshTrigger::Manual, |_| {});
        let restored = start().current_state();
        assert_eq!(restored.snapshot, success.snapshot);
        assert_eq!(restored.freshness.reason, FreshnessReason::Current);
        let snapshot = restored.snapshot.unwrap();
        assert_eq!(snapshot.scope.end_date, "2026-09-06");
        assert_eq!(snapshot.summary.collected_at, "2026-09-06T16:30:03Z");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_future_cache_does_not_block_a_valid_same_scope_refresh() {
        let future = summary_scope("2026-09-06", "2026-09-06T04:00:30Z");
        let store = Arc::new(MemoryStore::with(Some(future.clone())));
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
            7,
        ))]));
        let coordinator = CollectionCoordinator::with_parts(clock, collector, store.clone());
        coordinator.restore_from_store();
        let restored = coordinator.current_state();
        assert_eq!(restored.freshness.reason, FreshnessReason::ClockSkew);
        assert_eq!(restored.snapshot, Some(future));
        let state = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert_eq!(state.freshness.reason, FreshnessReason::Current);
        assert_eq!(store.load().unwrap().summary.today.total_tokens, 7);
    }

    #[test]
    fn restored_snapshot_shows_immediately_with_its_original_time_and_date() {
        let store = Arc::new(MemoryStore::with(Some(summary_scope(
            "2026-09-05",
            "2026-09-05T04:00:00Z",
        ))));
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:05Z",
            99,
        ))]));
        let coordinator =
            CollectionCoordinator::with_parts(clock.clone(), collector.clone(), store.clone());
        coordinator.restore_from_store();

        // Before any refresh: the restored snapshot is visible under its own
        // date, its original collected time, marked stale — last attempt is
        // still empty because no attempt ran in this process.
        let restored = coordinator.current_state();
        let snapshot = restored.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.summary.today.date, "2026-09-05");
        assert_eq!(snapshot.summary.collected_at, "2026-09-05T04:00:00Z");
        assert_eq!(snapshot.scope.end_date, "2026-09-05");
        assert_eq!(restored.freshness.reason, FreshnessReason::DateChanged);
        assert!(restored.last_attempt.is_none());

        // The first refresh still performs a real collection (the cache must
        // not fake a fresh state), then replaces the cache with the new
        // success and the new success time.
        let refreshed = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert_eq!(collector.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            refreshed.snapshot.as_ref().unwrap().summary.collected_at,
            "2026-09-06T04:00:05Z"
        );
        assert_eq!(
            refreshed.snapshot.as_ref().unwrap().scope.end_date,
            "2026-09-06"
        );
        assert_eq!(
            store.load().unwrap().summary.collected_at,
            "2026-09-06T04:00:05Z"
        );
    }

    #[test]
    fn failed_refresh_never_overwrites_the_persisted_cache() {
        let store = Arc::new(MemoryStore::with(Some(summary_scope(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
        ))));
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T05:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Err(AppError::filesystem(
            "hidden".into(),
        ))]));
        let coordinator =
            CollectionCoordinator::with_parts(clock.clone(), collector, store.clone());
        coordinator.restore_from_store();

        let failed = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        // The last success is still displayed (stale by now, but untouched).
        assert_eq!(
            failed.snapshot.as_ref().unwrap().summary.collected_at,
            "2026-09-06T04:00:00Z"
        );
        assert_eq!(failed.last_attempt.unwrap().outcome, RefreshOutcome::Failed);
        // The persisted cache was not touched by the failure.
        assert_eq!(
            store.load().unwrap().summary.collected_at,
            "2026-09-06T04:00:00Z"
        );
    }

    #[test]
    fn successful_refresh_persists_exactly_the_replaced_snapshot() {
        let store = Arc::new(MemoryStore::with(None));
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:00:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:00:02Z",
            7,
        ))]));
        let coordinator =
            CollectionCoordinator::with_parts(clock, collector.clone(), store.clone());

        coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert_eq!(collector.calls.load(Ordering::SeqCst), 1);
        let persisted = store.load().expect("success must be persisted");
        assert_eq!(persisted.summary.today.total_tokens, 7);
        assert_eq!(persisted.summary.collected_at, "2026-09-06T04:00:02Z");
    }

    #[test]
    fn same_day_restored_cache_never_fakes_a_fresh_skip() {
        // A restored cache collected within the 10-minute window must still
        // lead to exactly one real collection: the restored state has no
        // last-finished time in this process, so `cached_state_is_fresh`
        // cannot short-circuit it.
        let store = Arc::new(MemoryStore::with(Some(summary_scope(
            "2026-09-06",
            "2026-09-06T04:00:00Z",
        ))));
        let clock = Arc::new(FakeClock::new(
            "2026-09-06T04:05:00Z",
            "2026-09-06",
            "Asia/Shanghai",
        ));
        let collector = Arc::new(FakeCollector::new(vec![Ok(summary(
            "2026-09-06",
            "2026-09-06T04:05:02Z",
            11,
        ))]));
        let coordinator = CollectionCoordinator::with_parts(clock, collector.clone(), store);
        coordinator.restore_from_store();

        let state = coordinator.refresh(RefreshTrigger::Startup, |_| {});
        assert_eq!(collector.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.snapshot.as_ref().unwrap().summary.collected_at,
            "2026-09-06T04:05:02Z"
        );
    }

    fn summary_scope(end_date: &str, collected_at: &str) -> UsageSnapshot {
        let mut snap = UsageSnapshot {
            scope: UsageScope {
                start_date: (end_date.parse::<NaiveDate>().unwrap() - chrono::Duration::days(6))
                    .to_string(),
                end_date: end_date.to_string(),
                time_zone: "Asia/Shanghai".to_string(),
            },
            summary: summary(end_date, collected_at, 42),
        };
        snap.summary.today.date = end_date.to_string();
        snap.summary.last7_days[0].date = end_date.to_string();
        snap
    }
}
