//! T07 isolated worker queries and public history invariants. No real sources.
mod common;
use coding_agent_monitor_lib::{
    collector::{
        protocol::{DataSourceV1, DateWindowV1},
        snapshot_protocol::{AgentSpecV1, CollectorSnapshotRequestV1},
        supervisor, worker_runner,
    },
    sidecar::adapter::normalize_history,
    usage::UsageScope,
};

fn request(root: &std::path::Path, days: i64, zone: &str) -> CollectorSnapshotRequestV1 {
    let end = common::date("2026-01-03");
    CollectorSnapshotRequestV1 {
        version: 1,
        request_id: format!("history-{days}-{zone}"),
        agents: vec![AgentSpecV1 {
            agent: "claude".into(),
            source: DataSourceV1::Paths {
                roots: vec![root.join("claude").to_string_lossy().into_owned()],
            },
        }],
        window: Some(DateWindowV1 {
            start_inclusive: (end - chrono::Duration::days(days - 1)).to_string(),
            end_inclusive: end.to_string(),
        }),
        timezone: zone.into(),
    }
}
fn normalized(req: &CollectorSnapshotRequestV1) -> coding_agent_monitor_lib::usage::HistoryUsage {
    let response = worker_runner::collect_snapshot(req).expect("worker fixture");
    let window = req.window.as_ref().unwrap();
    normalize_history(
        &response,
        &UsageScope {
            start_date: window.start_inclusive.clone(),
            end_date: window.end_inclusive.clone(),
            time_zone: req.timezone.clone(),
        },
        "2026-01-03T12:00:00Z",
    )
    .expect("normalize")
}
#[test]
fn concurrent_ranges_timezones_sources_and_unknown_cost_are_isolated() {
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());
    worker_runner::clear_snapshot_result_cache_for_tests();
    let root = common::fixture_root("history");
    common::write_claude_session(
        &root,
        "test.jsonl",
        &[
            common::claude_line(
                "2025-12-15T12:00:00Z",
                "old",
                "unknown-test-model",
                100,
                10,
                0,
                None,
            ),
            common::claude_line(
                "2026-01-02T23:30:00Z",
                "new",
                "claude-sonnet-4-20250514",
                200,
                20,
                0,
                Some(0.01),
            ),
        ],
    );
    let marker = root.join("spawn-marker.txt");
    let mut env = common::EnvGuard::acquire();
    env.set("CAM_TEST_WORKER_SPAWN_MARKER", &marker);
    env.set("CAM_TEST_WORKER_SLEEP_MS", std::path::Path::new("50"));
    let seven = request(&root, 7, "UTC");
    let thirty = request(&root, 30, "UTC");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(12));
    let threads: Vec<_> = (0..12)
        .map(|i| {
            let req = if i % 2 == 0 {
                seven.clone()
            } else {
                thirty.clone()
            };
            let gate = barrier.clone();
            std::thread::spawn(move || {
                gate.wait();
                (i, normalized(&req))
            })
        })
        .collect();
    for handle in threads {
        let (i, h) = handle.join().unwrap();
        assert_eq!(h.days.len(), if i % 2 == 0 { 7 } else { 30 });
        assert_eq!(
            h.days.iter().map(|d| d.total_tokens).sum::<u64>(),
            if i % 2 == 0 { 220 } else { 330 }
        );
        assert_eq!(h.estimated_cost_usd.is_some(), i % 2 == 0);
        assert_eq!(h.days.last().unwrap().total_tokens, 0);
    }
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap().lines().count(),
        2,
        "twelve callers over two identities require exactly two serial workers"
    );
    let asia = normalized(&request(&root, 30, "Asia/Shanghai"));
    assert_eq!(
        asia.days.last().unwrap().total_tokens,
        220,
        "local midnight changes bucket"
    );
    assert_eq!(asia.days.first().unwrap().date, "2025-12-05");
    let empty = common::fixture_root("history-empty");
    common::write_claude_session(&empty, "empty.jsonl", &[]);
    let zero = normalized(&request(&empty, 30, "UTC"));
    assert!(zero.days.iter().all(|d| d.total_tokens == 0));
    assert_eq!(zero.estimated_cost_usd, None);
    assert_eq!(zero.known_cost_usd, None);
    assert_eq!(zero.priced_token_share, None);
    assert!(zero.missing_pricing_models.is_empty());
    let json = serde_json::to_value(&asia).unwrap();
    assert_eq!(json["scope"]["timeZone"], "Asia/Shanghai");
    assert!(json.get("last7Days").is_none());
    assert!(json.get("days").unwrap().is_array());
    // Invalid protocol cannot borrow the preceding success cache.
    let mut bad = thirty.clone();
    bad.version = 99;
    assert!(worker_runner::collect_snapshot(&bad).is_err());
    assert_eq!(normalized(&thirty).days.len(), 30);
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(empty).unwrap();
}

#[test]
fn worker_prices_astra_and_gemini_but_keeps_mixed_unknown_costs_unavailable() {
    use coding_agent_monitor_lib::usage::CostUnknownReason;

    let root = common::fixture_root("offline-pricing");
    let _env = common::isolate_env(&root);
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());

    // Codex includes cached tokens in input. The whole request changes rate
    // above 272k, even though the uncached part is below the threshold.
    let astra = |timestamp: &str, input: u64| {
        serde_json::json!({
            "timestamp": timestamp,
            "type": "event_msg",
            "payload": {"type": "token_count", "info": {
                "model": "gpt-6.3-astra",
                "last_token_usage": {
                    "input_tokens": input, "cached_input_tokens": 100_000,
                    "output_tokens": 1_000, "reasoning_output_tokens": 0,
                    "total_tokens": input + 1_000
                }
            }}
        })
        .to_string()
    };
    common::write_codex_session(
        &root,
        "astra.jsonl",
        &[
            astra("2026-01-02T12:00:00Z", 272_000),
            astra("2026-01-03T12:00:00Z", 272_001),
        ],
    );

    // One model per day, then a mixed day just outside the 7-day window.
    let gemini = |model: &str, days_before_jan_2: u64, id: &str| {
        let timestamp = common::DAY_1_SECONDS - days_before_jan_2 * 86_400;
        common::generation_blob(model, timestamp, 0, 100_000, 20_000, 1_000, id)
    };
    common::write_antigravity_db(
        &root.join("antigravity"),
        "pricing.db",
        &[
            gemini("gemini-4-hydrogen", 5, "h"),
            gemini("gemini-4-hydrogen-tiered-high", 4, "h-high"),
            gemini("gemini-4-neon", 3, "ne"),
            gemini("gemini-4-carbon", 2, "c"),
            gemini("gemini-4-helium", 1, "he"),
            gemini("gemini-4-carbon", 6, "priced"),
            gemini("MODEL_PLACEHOLDER_CAM_UNKNOWN", 6, "unpriced"),
        ],
    );
    let history = |days| {
        let mut req = request(&root, days, "UTC");
        req.agents = ["codex", "antigravity"]
            .into_iter()
            .map(|agent| AgentSpecV1 {
                agent: agent.into(),
                source: DataSourceV1::Paths {
                    roots: vec![root.join(agent).to_string_lossy().into_owned()],
                },
            })
            .collect();
        normalized(&req)
    };
    let week = history(7);
    // USD including cache reads. Astra uses $8/$0.40/$40 per million
    // (fresh/cached/output) on Jan 2 and $16/$0.80/$60 on Jan 3.
    let gemini_cost = |input: f64, cache: f64, output: f64| {
        (100_000.0 * input + 20_000.0 * cache + 1_000.0 * output) / 1_000_000.0
    };
    let hydrogen = gemini_cost(1.5, 0.075, 7.5);
    let expected = [
        hydrogen,
        hydrogen,
        gemini_cost(3.0, 0.15, 15.0),
        gemini_cost(4.0, 0.2, 20.0),
        gemini_cost(1.5, 0.075, 7.5),
        1.456,
        2.892016,
    ];
    assert_eq!(week.days.len(), expected.len());
    for (day, cost) in week.days.iter().zip(expected) {
        assert_eq!(day.cost_unknown_reason, None, "{}", day.date);
        let actual = day.estimated_cost_usd.expect("priced day");
        assert!(
            (actual - cost).abs() < 1e-9,
            "{}: {actual} vs {cost}",
            day.date
        );
    }
    assert!((week.estimated_cost_usd.unwrap() - expected.iter().sum::<f64>()).abs() < 1e-9);
    let month = history(30);
    let mixed = month
        .days
        .iter()
        .find(|day| day.date == "2025-12-27")
        .unwrap();
    assert_eq!(mixed.total_tokens, 242_000);
    assert_eq!(
        mixed.cost_unknown_reason,
        Some(CostUnknownReason::MissingModelPricing)
    );
    assert_eq!(mixed.estimated_cost_usd, None);
    assert_eq!(mixed.known_cost_usd, Some(0.424));
    assert_eq!(mixed.priced_token_share, Some(0.5));
    assert_eq!(mixed.agents[0].known_cost_usd, mixed.known_cost_usd);
    assert_eq!(mixed.missing_pricing_models.len(), 1);
    assert_eq!(mixed.missing_pricing_models[0].agent_id, "antigravity");
    assert_eq!(month.estimated_cost_usd, None);
    assert_eq!(month.missing_pricing_models, mixed.missing_pricing_models);
    assert_eq!(month.cost_unknown_reason, mixed.cost_unknown_reason);
    assert!((month.known_cost_usd.unwrap() - expected.iter().sum::<f64>() - 0.424).abs() < 1e-9);
    let total = month.days.iter().map(|day| day.total_tokens).sum::<u64>();
    assert_eq!(
        month.priced_token_share,
        Some((total - 121_000) as f64 / total as f64)
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn worker_preserves_the_sol_astra_and_gpt55_subtotal_when_an_unknown_model_is_added() {
    let root = common::fixture_root("sol-subtotal");
    let _env = common::isolate_env(&root);
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());
    let unknown = "cam-unknown-precision-test";
    for model in ["gpt-6.3-astra", "gpt-5.5", "gpt-6.2-sol", unknown] {
        let mut entries = vec![common::codex_line(
            "2026-01-03T12:00:00Z",
            model,
            500,
            0,
            20,
            0,
        )];
        if model != unknown {
            entries.push(common::codex_line(
                "2026-01-02T12:00:00Z",
                model,
                500,
                0,
                20,
                0,
            ));
        }
        common::write_codex_session(&root, &format!("{model}.jsonl"), &entries);
    }
    let mut req = request(&root, 7, "UTC");
    req.agents = vec![AgentSpecV1 {
        agent: "codex".into(),
        source: DataSourceV1::Paths {
            roots: vec![root.join("codex").to_string_lossy().into_owned()],
        },
    }];
    let history = normalized(&req);
    let full = &history.days[5];
    let partial = &history.days[6];
    assert_eq!(full.total_tokens, 1560);
    assert_eq!(full.estimated_cost_usd, Some(0.0091));
    assert_eq!(full.known_cost_usd, None);
    assert_eq!(full.priced_token_share, Some(1.0));
    assert!(full.missing_pricing_models.is_empty());
    assert_eq!(partial.total_tokens, 2080);
    assert_eq!(partial.estimated_cost_usd, None);
    assert_eq!(partial.known_cost_usd, full.estimated_cost_usd);
    assert_eq!(partial.priced_token_share, Some(0.75));
    assert_eq!(partial.agents[0].missing_pricing_models, [unknown]);
    assert_eq!(partial.agents[0].estimated_cost_usd, None);
    assert_eq!(partial.agents[0].known_cost_usd, Some(0.0091));
    assert_eq!(history.estimated_cost_usd, None);
    assert_eq!(history.known_cost_usd, Some(0.0182));
    assert_eq!(history.priced_token_share, Some(6.0 / 7.0));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn worker_preserves_explicit_costs_on_a_single_mixed_model_without_guessing_coverage() {
    let root = common::fixture_root("single-mixed-model");
    let _env = common::isolate_env(&root);
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());
    let model = "cam-mixed-claude";
    let entry = |stamp, id, cost| common::claude_line(stamp, id, model, 100, 10, 0, cost);
    common::write_claude_session(
        &root,
        "test.jsonl",
        &[
            entry("2026-01-02T12:00:00Z", "paid", Some(0.125)),
            entry("2026-01-02T12:01:00Z", "unknown", None),
            entry("2026-01-03T12:00:00Z", "other-unknown", None),
            entry("2026-01-03T12:01:00Z", "zero", Some(0.0)),
        ],
    );
    let history = normalized(&request(&root, 7, "UTC"));
    for (day, amount) in history.days[5..].iter().zip([0.125, 0.0]) {
        assert_eq!(day.total_tokens, 220);
        assert_eq!(day.estimated_cost_usd, None);
        assert_eq!(day.known_cost_usd, Some(amount));
        assert_eq!(day.priced_token_share, None);
        assert_eq!(day.agents[0].known_cost_usd, Some(amount));
        assert_eq!(day.agents[0].missing_pricing_models, [model]);
        assert_eq!(day.agents[0].priced_token_share, None);
    }
    assert_eq!(history.known_cost_usd, Some(0.125));
    assert_eq!(history.priced_token_share, None);
    assert_eq!(history.missing_pricing_models.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn history_empty_calendar_boundaries_and_failure_never_fill_success() {
    use coding_agent_monitor_lib::collector::snapshot_protocol::CollectorSnapshotResponseV1;
    let empty = CollectorSnapshotResponseV1::ok("empty", vec![]);
    for (start, end, count) in [
        ("2024-02-01", "2024-03-01", 30),
        ("2025-12-28", "2026-01-03", 7),
    ] {
        let scope = UsageScope {
            start_date: start.into(),
            end_date: end.into(),
            time_zone: "UTC".into(),
        };
        let h = normalize_history(&empty, &scope, "2026-01-03T12:00:00Z").unwrap();
        assert_eq!(h.days.len(), count);
        assert_eq!(h.days.first().unwrap().date, start);
        assert_eq!(h.days.last().unwrap().date, end);
        assert!(h
            .days
            .iter()
            .all(|d| d.total_tokens == 0 && d.estimated_cost_usd.is_none()));
    }
    let bad_scope = UsageScope {
        start_date: "2026-01-03".into(),
        end_date: "2026-01-01".into(),
        time_zone: "UTC".into(),
    };
    assert!(normalize_history(&empty, &bad_scope, "now").is_err());
}

#[test]
fn history_rejects_structured_failure_and_preserves_range_diagnostics() {
    use coding_agent_monitor_lib::collector::snapshot_protocol::CollectorSnapshotResponseV1;
    let scope = UsageScope {
        start_date: "2025-12-05".into(),
        end_date: "2026-01-03".into(),
        time_zone: "UTC".into(),
    };
    let failed: CollectorSnapshotResponseV1 = serde_json::from_value(serde_json::json!({
        "version": 1, "request_id": "failed", "agents": [{"agent": "claude", "status": "error",
        "error": {"code": "source_unavailable", "message": "synthetic failure"}}]
    }))
    .unwrap();
    assert!(normalize_history(&failed, &scope, "2026-01-03T12:00:00Z").is_err());
    let skipped: CollectorSnapshotResponseV1 = serde_json::from_value(serde_json::json!({
        "version": 1, "request_id": "skips", "agents": [{"agent": "claude", "status": "ok",
        "report": {"records": [], "diagnostics": [{"kind": "corrupt_record", "file": "synthetic-private-path", "details": "synthetic private text"}]}}]
    })).unwrap();
    let h = normalize_history(&skipped, &scope, "2026-01-03T12:00:00Z").unwrap();
    assert_eq!(
        h.coverage.status,
        coding_agent_monitor_lib::usage::CoverageStatus::PossiblyIncomplete
    );
    assert_eq!(h.coverage.diagnostics[0].count, 1);
    assert!(!serde_json::to_string(&h)
        .unwrap()
        .contains("synthetic-private"));
    assert!(h.days.iter().all(|d| d.total_tokens == 0));
}
