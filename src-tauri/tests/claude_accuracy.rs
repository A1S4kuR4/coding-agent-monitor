//! Synthetic single-line Claude records. No user roots or environment discovery.
mod common;
use coding_agent_monitor_lib::{
    collector::{
        ccusage::AgentCollector,
        protocol::{DataSourceV1, DateWindowV1},
        snapshot_protocol::{AgentSpecV1, CollectorSnapshotRequestV1},
        supervisor, worker_runner, AgentKind, CollectRequest, Collector, DataSource,
        DiagnosticKind,
    },
    sidecar::adapter::{normalize_history, normalize_snapshot},
    usage::UsageScope,
};
use std::{fs, path::Path};

const STAMP: &str = "2026-01-03T12:00:00Z";
const MODEL: &str = "claude-sonnet-4-20250514";
fn record(id: &str) -> String {
    common::claude_line(STAMP, id, MODEL, 100, 20, 0, None)
}
fn write(root: &Path, contents: &str) {
    fs::write(root.join("claude/projects/fixture.jsonl"), contents).unwrap();
}
fn read(root: &Path, agent: AgentKind) -> coding_agent_monitor_lib::collector::CollectResult {
    AgentCollector::new(agent)
        .collect(
            &CollectRequest::new(agent).with_source(DataSource::Paths(vec![root.join("claude")])),
        )
        .unwrap()
}

#[test]
fn whitespace_never_changes_daily_counts_or_pricing() {
    let root = common::fixture_root("claude-whitespace");
    let _env = common::isolate_env(&root);
    for separator in [":", ": ", " :  ", "\t:\t", ":\t"] {
        for ending in ["", "\n", "\r\n"] {
            let line = record("a").replace("\"usage\":", &format!("\"usage\"{separator}"));
            write(&root, &format!("{line}{ending}"));
            for agent in [AgentKind::Claude, AgentKind::ClaudeDesktop] {
                let report = read(&root, agent);
                assert!(report.diagnostics.is_empty());
                assert_eq!(
                    report.records.len(),
                    1,
                    "{agent:?} {separator:?} {ending:?}"
                );
                let day = &report.records[0];
                assert_eq!(day.date, common::date("2026-01-03"));
                assert_eq!(day.agent, agent);
                assert_eq!(day.total_tokens, 120);
                assert_eq!((day.input_tokens, day.output_tokens), (100, 20));
                assert_eq!(day.models_used[0].0, MODEL);
                assert_eq!(day.cost.unwrap().as_nano_usd(), 600_000);
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn replay_and_nested_records_are_stable_with_whitespace() {
    let root = common::fixture_root("claude-replays");
    let _env = common::isolate_env(&root);
    let spaced = |s: String| s.replace("\"usage\":", "\"usage\" :\t");
    let mut rows = [record("a"), spaced(record("b")), spaced(record("a"))];
    for _ in 0..2 {
        write(&root, &rows.join("\n"));
        let result = read(&root, AgentKind::Claude);
        assert_eq!(result.records[0].total_tokens, 240);
        assert!(result.diagnostics.is_empty());
        rows.reverse();
    }
    let replay = record("a").replace(
        "\"requestId\":\"a\"",
        "\"requestId\":\"side\",\"isSidechain\":true",
    );
    let progress = format!(r#"{{"data":{{"message":{replay}}}}}"#);
    // Advisor iterations are supported on direct messages. Exercise both
    // a replay and a distinct nested progress message in the same file.
    let advisor = record("b").replace(
        "\"input_tokens\":100",
        r#""input_tokens":100,"iterations":[{"type":"advisor_message","model":"claude-sonnet-4-20250514","input_tokens":10,"output_tokens":2}]"#,
    );
    let nested = format!(r#"{{"data":{{"message":{}}}}}"#, record("c"));
    let records = [record("a"), progress, advisor, nested].join("\n");
    write(&root, &records);
    let expected = read(&root, AgentKind::Claude);
    assert_eq!(expected.records[0].total_tokens, 372);
    write(&root, &spaced(records));
    let actual = read(&root, AgentKind::Claude);
    assert_eq!(actual.records, expected.records);
    assert!(actual.diagnostics.is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn corrupt_candidates_are_diagnosed_but_ordinary_text_is_ignored() {
    let root = common::fixture_root("claude-corrupt");
    let _env = common::isolate_env(&root);
    let ignored = r#"{"message":{"content":"example \"usage\": { and \"model\": null"}}
{"type":"status","content":"no usage"}"#;
    let ok = record("ok");
    let bad_model = |value: &str| record("bad").replace(&format!("\"model\":\"{MODEL}\""), value);
    for bad in [
        String::new(),
        "{\"message\":{\"usage\" : {".into(),
        record("bad").replace(STAMP, "invalid"),
        bad_model("\"model\":null"),
        bad_model("\"model\" : \tnull"),
    ] {
        write(&root, &format!("{ignored}\n{ok}\n{bad}"));
        let report = read(&root, AgentKind::Claude);
        assert_eq!(report.records[0].total_tokens, 120);
        assert_eq!(report.diagnostics.len(), usize::from(!bad.is_empty()));
        assert!(report
            .diagnostics
            .iter()
            .all(|d| d.kind == DiagnosticKind::CorruptRecord));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn worker_preserves_unpriced_tokens_and_both_claude_identities() {
    let root = common::fixture_root("claude-range");
    let _env = common::isolate_env(&root);
    supervisor::set_worker_exe_override(env!("CARGO_BIN_EXE_coding-agent-monitor").into());
    let missing = common::claude_line(STAMP, "other", "cam-unknown-example", 10, 2, 3, None)
        .replace(
            "\"cache_creation_input_tokens\":0",
            "\"cache_creation_input_tokens\":4",
        );
    let lines = format!("{}\r\n{}\r\n", record("a"), missing).replace("\"usage\":", "\"usage\" : ");
    write(&root, &lines);
    let req = |start: &str| CollectorSnapshotRequestV1 {
        version: 1,
        request_id: "whitespace-history".into(),
        agents: ["claude", "claude-desktop"]
            .into_iter()
            .map(|agent| AgentSpecV1 {
                agent: agent.into(),
                source: DataSourceV1::Paths {
                    roots: vec![root.join("claude").to_string_lossy().into_owned()],
                },
            })
            .collect(),
        window: Some(DateWindowV1 {
            start_inclusive: start.into(),
            end_inclusive: "2026-01-03".into(),
        }),
        timezone: "UTC".into(),
    };
    let report = read(&root, AgentKind::Claude);
    assert_eq!(report.records[0].total_tokens, 139);
    assert_eq!(report.records[0].models_missing_pricing.len(), 1);
    let week = worker_runner::collect_snapshot(&req("2025-12-28")).unwrap();
    let snapshot = normalize_snapshot(&week, "2026-01-03", STAMP).unwrap();
    let month = worker_runner::collect_snapshot(&req("2025-12-05")).unwrap();
    let history = normalize_history(
        &month,
        &UsageScope {
            start_date: "2025-12-05".into(),
            end_date: "2026-01-03".into(),
            time_zone: "UTC".into(),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(snapshot.last7_days, &history.days[23..]);
    assert!(snapshot.coverage.diagnostics.is_empty());
    let day = &snapshot.today;
    assert_eq!(day.total_tokens, 278);
    assert_eq!(day.agents.len(), 2);
    assert!(day.agents.iter().all(|a| a.tokens == 139));
    let b = &day.token_breakdown;
    assert_eq!(
        (
            b.input_tokens,
            b.output_tokens,
            b.cache_read_tokens,
            b.cache_creation_tokens,
            b.reasoning_tokens,
            b.unclassified_tokens
        ),
        (220, 44, 6, 8, 0, 0)
    );
    assert!(day.estimated_cost_usd.is_none() && history.estimated_cost_usd.is_none());
    assert!(history.days[..29].iter().all(|d| d.total_tokens == 0));
    fs::remove_dir_all(root).unwrap();
}
