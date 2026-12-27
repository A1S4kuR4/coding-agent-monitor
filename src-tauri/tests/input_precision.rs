//! Synthetic compatibility regressions through the collector and product worker.
mod common;

use coding_agent_monitor_lib::{
    collector::{
        ccusage::AgentCollector,
        protocol::{DataSourceV1, DateWindowV1},
        snapshot_protocol::{AgentSpecV1, CollectorSnapshotRequestV1},
        supervisor, worker_runner, AgentKind, CollectRequest, CollectResult, Collector, DataSource,
        DiagnosticKind,
    },
    sidecar::adapter::{normalize_history, normalize_snapshot},
    usage::UsageScope,
};
use std::{fs, path::Path};

fn collect(root: &Path, agent: AgentKind) -> CollectResult {
    AgentCollector::new(agent)
        .collect(&CollectRequest::new(agent).with_source(DataSource::Paths(vec![root.to_owned()])))
        .unwrap()
}

fn codex(timestamp: &str) -> String {
    common::codex_line(timestamp, "gpt-5.2", 500, 0, 20, 0)
}

fn claude(timestamp: &str, id: &str) -> String {
    common::claude_line(timestamp, id, "claude-sonnet-4-20250514", 100, 10, 0, None)
}

#[test]
fn codex_json_separators_preserve_usage_and_ignore_unrelated_text() {
    let root = common::fixture_root("codex-separators");
    let _env = common::isolate_env(&root);
    let row = codex("2026-12-27T07:51:23.000Z");
    let decoy = common::codex_line("2026-12-27T07:51:24.000Z", "gpt-5.2", 900, 0, 10, 0);
    let unrelated = serde_json::json!({"type": "message", "content": decoy}).to_string();
    for (colon, comma) in [
        (":", ","),
        (":", ", "),
        (": ", ","),
        (": ", ", "),
        ("\t:\t", " ,\t"),
    ] {
        // Change only separators, never the colons inside the timestamp.
        let formatted = row
            .replace("\":", &format!("\"{colon}"))
            .replace(',', comma);
        common::write_codex_session(
            &root,
            "a.jsonl",
            &[format!("{unrelated}\r\n \t{formatted} \r\n")],
        );
        let report = collect(&root.join("codex"), AgentKind::Codex);
        assert_eq!(report.records.len(), 1, "{colon:?} {comma:?}");
        assert!(report.diagnostics.is_empty());
        let day = &report.records[0];
        assert_eq!(
            (day.input_tokens, day.output_tokens, day.total_tokens),
            (500, 20, 520)
        );
        assert_eq!(day.cost.unwrap().as_nano_usd(), 1_155_000);
        assert_eq!(day.models_used, [common::model("gpt-5.2")]);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn both_claude_sources_keep_fractional_seconds_and_reject_bad_dates() {
    let root = common::fixture_root("claude-precision");
    let _env = common::isolate_env(&root);
    for suffix in [".341Z", ".341553Z", ".341553+00:00", ".341553999Z"] {
        let stamp = format!("2026-12-27T07:38:14{suffix}");
        common::write_claude_session(
            &root,
            "a.jsonl",
            &[
                claude(&stamp, "ok"),
                common::claude_line(
                    "2026-12-27T07:38:14.341x53Z",
                    "invalid",
                    "claude-sonnet-4-20250514",
                    900,
                    10,
                    0,
                    None,
                ),
            ],
        );
        for agent in [AgentKind::Claude, AgentKind::ClaudeDesktop] {
            let report = collect(&root.join("claude"), agent);
            assert_eq!(report.records.len(), 1, "{agent:?} {suffix}");
            assert_eq!(report.diagnostics.len(), 1);
            assert_eq!(report.diagnostics[0].kind, DiagnosticKind::CorruptRecord);
            let day = &report.records[0];
            assert_eq!(day.agent, agent);
            assert_eq!(day.date, common::date("2026-12-27"));
            assert_eq!(
                (day.input_tokens, day.output_tokens, day.total_tokens),
                (100, 10, 110)
            );
            assert_eq!(day.cost.unwrap().as_nano_usd(), 450_000);
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn worker_preserves_local_midnight_and_deduplicates_mixed_replays_in_both_ranges() {
    let root = common::fixture_root("precision-history");
    let _env = common::isolate_env(&root);
    // This is the sole worker test in this binary. The override lasts until process exit.
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());

    let spaced = |line: String| line.replace("\":", "\": ");
    let today = codex("2026-01-02T16:00:00.000Z");
    common::write_codex_session(
        &root,
        "a.jsonl",
        &[spaced(codex("2025-12-15T12:00:00.000Z")), today.clone()],
    );
    common::write_codex_session(
        &root,
        "b.jsonl",
        &[spaced(today), spaced(codex("2026-01-02T16:01:00.000Z"))],
    );
    common::write_claude_session(
        &root,
        "a.jsonl",
        &[
            claude("2025-12-15T12:00:00.341553Z", "old"),
            claude("2026-01-02T15:59:59.999999999Z", "before"),
            claude("2026-01-03T00:00:00.000001+08:00", "after"),
            claude("2026-01-02T16:00:00.000Z", "after"),
            claude("2026-01-03T16:00:00.000001Z", "outside"),
        ],
    );
    let request = |start: &str| CollectorSnapshotRequestV1 {
        version: 1,
        request_id: format!("precision-{start}"),
        agents: [
            ("codex", "codex"),
            ("claude", "claude"),
            ("claude-desktop", "claude"),
        ]
        .into_iter()
        .map(|(agent, dir)| AgentSpecV1 {
            agent: agent.into(),
            source: DataSourceV1::Paths {
                roots: vec![root.join(dir).to_string_lossy().into_owned()],
            },
        })
        .collect(),
        window: Some(DateWindowV1 {
            start_inclusive: start.into(),
            end_inclusive: "2026-01-03".into(),
        }),
        timezone: "Asia/Shanghai".into(),
    };
    let stamp = "2026-01-03T12:00:00Z";
    let week = worker_runner::collect_snapshot(&request("2025-12-28")).unwrap();
    let month = worker_runner::collect_snapshot(&request("2025-12-05")).unwrap();
    let summary = normalize_snapshot(&week, "2026-01-03", stamp).unwrap();
    let history = normalize_history(
        &month,
        &UsageScope {
            start_date: "2025-12-05".into(),
            end_date: "2026-01-03".into(),
            time_zone: "Asia/Shanghai".into(),
        },
        stamp,
    )
    .unwrap();
    assert_eq!(summary.last7_days, &history.days[23..]);
    assert_eq!(history.days[10].total_tokens, 740);
    assert_eq!(history.days[28].total_tokens, 220);
    assert_eq!(summary.today.total_tokens, 1_260);
    assert_eq!(summary.today.agents.len(), 3);
    assert_eq!(
        history.days.iter().map(|d| d.total_tokens).sum::<u64>(),
        2_220
    );
    // Three Codex events and three events per Claude source.
    assert!((history.estimated_cost_usd.unwrap() - 0.006165).abs() < 1e-9);
    assert!(history.coverage.diagnostics.is_empty());
    assert!(summary.coverage.diagnostics.is_empty());
    fs::remove_dir_all(root).unwrap();
}
