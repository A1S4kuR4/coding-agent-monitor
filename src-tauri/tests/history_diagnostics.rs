//! Check the native diagnostic entry point without launching a window.
//! Explicit sandbox roots only. No test grants local-discovery permission.
use std::process::Command;

fn diagnostic(script: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_coding-agent-monitor"));
    command.args(["--cam-history-diagnostics", script]);
    for (key, _) in std::env::vars_os() {
        let k = key.to_string_lossy().to_ascii_uppercase();
        if k.starts_with("CAM_HISTORY_")
            || k.starts_with("CAM_TEST_WORKER_")
            || k == "CAM_WORKER_SEGMENT_LOG"
        {
            command.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

#[test]
fn diagnostic_entry_fails_closed_without_consent() {
    let disabled = diagnostic("30").output().unwrap();
    assert_eq!(disabled.status.code(), Some(64));
    assert!(disabled.stdout.is_empty() && disabled.stderr.is_empty());
    let no_roots = diagnostic("30")
        .env("CAM_HISTORY_DIAGNOSTICS", "1")
        .output()
        .unwrap();
    assert_eq!(no_roots.status.code(), Some(64));
    assert!(no_roots.stdout.is_empty() && no_roots.stderr.is_empty());
    let check = diagnostic("--check").output().unwrap();
    assert_eq!(
        check.status.code(),
        Some(if cfg!(feature = "history-diagnostics") {
            0
        } else {
            64
        })
    );
}

#[cfg(feature = "history-diagnostics")]
mod enabled {
    use super::diagnostic;
    use serde_json::Value;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn run(script: &str, injection: &[(&str, &str)], code: i32) -> Vec<Value> {
        let scratch = std::env::temp_dir().canonicalize().unwrap();
        let root = scratch.join(format!(
            "cam-PRIVATE-SENTINEL-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let projects = root.join("claude/projects/PRIVATE-SENTINEL");
        std::fs::create_dir_all(&projects).unwrap();
        let row = serde_json::json!({
            "timestamp": chrono::Utc::now().to_rfc3339(), "sessionId":"PRIVATE-SENTINEL",
            "requestId": "PRIVATE-SENTINEL", "message": {
                "id":"PRIVATE-SENTINEL", "model":"claude-sonnet-4-20250514",
                "usage": {"input_tokens":100, "output_tokens":10, "cache_read_input_tokens":0, "cache_creation_input_tokens":0}
            }
        });
        std::fs::write(projects.join("sample.jsonl"), row.to_string()).unwrap();
        let mut command = diagnostic(script);
        for name in [
            "HOME",
            "USERPROFILE",
            "XDG_CONFIG_HOME",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            command.env(name, &root);
        }
        let output = command
            .env("CAM_HISTORY_DIAGNOSTICS", "1")
            .env("CAM_HISTORY_DIAGNOSTICS_SANDBOX", &root)
            .envs(injection.iter().copied())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code));
        assert!(output.stdout.is_empty());
        assert!(!root.join("com.codingagentmonitor").exists());
        let text = String::from_utf8(output.stderr).unwrap();
        assert!(!text.contains("PRIVATE-SENTINEL"));
        assert!(!text.contains("claude"));
        assert!(!text.contains("tokens"));
        assert!(!text.contains("worker-fault"));
        let events = text
            .lines()
            .map(|line| {
                let event: Value = serde_json::from_str(line).expect("one bounded JSON record");
                for (key, value) in event.as_object().unwrap() {
                    if key == "stage" {
                        assert!(value
                            .as_str()
                            .unwrap()
                            .chars()
                            .all(|ch| ch.is_ascii_lowercase() || ch == '_'));
                    } else {
                        assert!(matches!(
                            key.as_str(),
                            "traceId" | "batchId" | "days" | "source" | "atUs" | "us"
                        ));
                        assert!(value.is_u64());
                    }
                }
                event
            })
            .collect();
        assert_eq!(
            root.canonicalize().unwrap().parent(),
            Some(scratch.as_path())
        );
        std::fs::remove_dir_all(root).unwrap();
        events
    }

    #[test]
    fn timed_batches_match_queue_join_and_cache() {
        let events = run(
            "7+30@75+30@100,30",
            &[("CAM_HISTORY_DIAGNOSTICS_DELAY", "worker:450")],
            0,
        );
        let stages = |name: &str| {
            events
                .iter()
                .filter(|e| e["stage"] == name)
                .collect::<Vec<_>>()
        };
        let launches = stages("launch");
        assert_eq!(launches.len(), 2);
        assert_eq!(stages("complete").len(), 4);
        assert_eq!(stages("wait_other").len(), 2);
        assert_eq!(stages("wait_same").len(), 1);
        assert_eq!(stages("cached_success").len(), 1);
        for stage in ["join", "cached_success"] {
            assert_eq!(stages(stage)[0]["batchId"], launches[1]["batchId"]);
        }
        assert_eq!(stages("worker_injected").len(), 2);
        for delay in stages("worker_injected") {
            assert!(delay["us"].as_u64().unwrap() >= 360_000);
        }
        assert_eq!(stages("source_collect").len(), 36);
        assert_eq!(stages("source_convert").len(), 36);
    }

    #[test]
    fn isolated_stage_injection_does_not_create_another_worker() {
        for name in ["schedule", "normalize"] {
            let events = run(
                "30",
                &[("CAM_HISTORY_DIAGNOSTICS_DELAY", &format!("{name}:200"))],
                0,
            );
            let elapsed = events.iter().find(|e| e["stage"] == name).unwrap()["us"]
                .as_u64()
                .unwrap();
            assert!(elapsed >= 160_000);
            assert_eq!(events.iter().filter(|e| e["stage"] == "launch").count(), 1);
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn failure_cache_and_truncated_stderr_never_replay_worker_text() {
        let events = run("30,30", &[("CAM_TEST_WORKER_EXIT", "3")], 1);
        assert_eq!(events.iter().filter(|e| e["stage"] == "failed").count(), 2);
        assert_eq!(
            events
                .iter()
                .filter(|e| e["stage"] == "cached_failure")
                .count(),
            1
        );
        assert_eq!(events.iter().filter(|e| e["stage"] == "launch").count(), 1);
        assert!(events.iter().any(|e| e["stage"] == "worker_marks_missing"));
        let events = run("30", &[("CAM_TEST_WORKER_STDERR_FLOOD", "1")], 0);
        assert!(events.iter().any(|e| e["stage"] == "worker_marks_missing"));
        assert!(events.iter().any(|e| e["stage"] == "complete"));
    }
}
