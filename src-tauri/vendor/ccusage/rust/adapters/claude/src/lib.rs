use ccusage_adapter_common::{chunk_file_indexes_by_size, read_files_parallel};
use ccusage_core::*;

mod daily;
mod paths;

use std::{
    fs,
    hash::{Hash, Hasher},
    path::Path,
    sync::Arc,
};

use jiff::tz::TimeZone as JiffTimeZone;
use memchr::memmem;
use rustc_hash::FxHasher;
use serde::Deserialize;

use crate::{
    LoadedEntry, LoadedFile, PricingMap, Result, Speed, TimestampMs, TokenUsageRaw, UsageEntry,
    UsageSummary, calculate_cost, calculate_cost_for_usage,
    cli::{CostMode, SharedArgs},
    debug_log,
    fast::{FxHashMap, SmallIndexVec, byte_lines, suffix_string},
    format_date_tz, log_level, missing_pricing_model_for_usage, parse_ts_timestamp, parse_tz,
    progress,
};

#[doc(hidden)]
pub use paths::timestamp_from_line;
pub use paths::usage_files;
pub(crate) use paths::{claude_paths, extract_project, extract_session_parts};

pub fn load_entries(shared: &SharedArgs, project_filter: Option<&str>) -> Result<Vec<LoadedEntry>> {
    progress::track_usage_load(progress::UsageLoadAgent("Claude"), shared.json, || {
        load_entries_inner(shared, project_filter)
    })
}

pub fn load_daily_summaries(
    shared: &SharedArgs,
    project_filter: Option<&str>,
    group_by_project: bool,
) -> Result<Vec<UsageSummary>> {
    progress::track_usage_load(progress::UsageLoadAgent("Claude"), shared.json, || {
        daily::load_daily_summaries_inner(shared, project_filter, group_by_project)
    })
}

fn load_entries_inner(
    shared: &SharedArgs,
    project_filter: Option<&str>,
) -> Result<Vec<LoadedEntry>> {
    let paths = claude_paths()?;
    debug_log(
        shared,
        format!(
            "Scanning Claude data directories: {}",
            paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let files = usage_files(&paths, project_filter);
    debug_log(shared, format!("Found {} JSONL usage files", files.len()));
    if files.is_empty() {
        return Ok(Vec::new());
    }

    let pricing = if shared.mode == CostMode::Display {
        None
    } else {
        Some(PricingMap::load_with_overrides(
            shared.offline,
            log_level() != Some(0),
            shared.pricing_overrides.iter(),
        ))
    };
    let tz = parse_tz(shared.timezone.as_deref());
    let mode = shared.mode;
    let loaded_files = read_files_parallel(&files, shared.single_thread, |file| {
        read_usage_file(file, tz.as_ref(), mode, pricing.as_ref())
    });
    let loaded_entry_count = loaded_files
        .iter()
        .map(|file| file.entries.len())
        .sum::<usize>();
    debug_log(
        shared,
        format!(
            "Loaded {loaded_entry_count} usage entries from {} JSONL files",
            loaded_files.len()
        ),
    );

    let mut deduped_indexes: FxHashMap<u64, SmallIndexVec> = FxHashMap::default();
    let mut deduped: Vec<LoadedEntry> =
        Vec::with_capacity(loaded_files.iter().map(|file| file.entries.len()).sum());
    for loaded_file in loaded_files {
        for entry in loaded_file.entries {
            if let Some(filter) = project_filter
                && entry.project.as_ref() != filter
            {
                continue;
            }
            push_deduped_entry(entry, &mut deduped_indexes, &mut deduped);
        }
    }
    debug_log(
        shared,
        format!("Kept {} usage entries after deduplication", deduped.len()),
    );
    Ok(deduped)
}

fn usage_token_total(data: &UsageEntry) -> u64 {
    let usage = data.message.usage;
    usage.input_tokens
        + usage.output_tokens
        + usage.cache_creation_token_count()
        + usage.cache_read_input_tokens
}

fn should_replace_deduped_entry(candidate: &UsageEntry, existing: &UsageEntry) -> bool {
    let candidate_is_sidechain = is_sidechain_usage_entry(candidate);
    let existing_is_sidechain = is_sidechain_usage_entry(existing);
    if candidate_is_sidechain != existing_is_sidechain {
        return existing_is_sidechain;
    }

    let candidate_total = usage_token_total(candidate);
    let existing_total = usage_token_total(existing);
    if candidate_total != existing_total {
        return candidate_total > existing_total;
    }

    candidate.message.usage.speed.is_some() && existing.message.usage.speed.is_none()
}

fn push_deduped_entry(
    entry: LoadedEntry,
    deduped_indexes: &mut FxHashMap<u64, SmallIndexVec>,
    deduped: &mut Vec<LoadedEntry>,
) {
    let dedupe_lookup = entry.data.message.id.as_deref().map(|message_id| {
        let request_id = entry.data.request_id.as_deref();
        let exact_hash = usage_dedupe_hash(message_id, request_id);
        let existing_index = deduped_indexes
            .get(&exact_hash)
            .and_then(|indexes| {
                indexes.iter().copied().find(|&index| {
                    loaded_entry_matches_dedupe_key(&deduped[index], message_id, request_id)
                })
            })
            .or_else(|| {
                // /btw sidechain logs can replay parent messages with new request IDs.
                let message_hash = usage_dedupe_hash(message_id, None);
                let candidate_is_sidechain = is_sidechain_usage_entry(&entry.data);
                deduped_indexes.get(&message_hash).and_then(|indexes| {
                    indexes.iter().copied().find(|&index| {
                        loaded_entry_matches_sidechain_dedupe_key(
                            &deduped[index],
                            message_id,
                            candidate_is_sidechain,
                        )
                    })
                })
            });
        (exact_hash, existing_index)
    });

    if let Some((hash, Some(index))) = dedupe_lookup {
        if should_replace_deduped_entry(&entry.data, &deduped[index].data) {
            deduped[index] = entry;
            push_deduped_index(deduped_indexes, hash, index);
            if let Some(message_id) = deduped[index].data.message.id.as_deref() {
                push_deduped_index(deduped_indexes, usage_dedupe_hash(message_id, None), index);
            }
        }
        return;
    }

    let index = deduped.len();
    deduped.push(entry);
    if let Some((hash, None)) = dedupe_lookup {
        push_deduped_index(deduped_indexes, hash, index);
        if let Some(message_id) = deduped[index].data.message.id.as_deref() {
            push_deduped_index(deduped_indexes, usage_dedupe_hash(message_id, None), index);
        }
    }
}

fn usage_dedupe_hash(message_id: &str, request_id: Option<&str>) -> u64 {
    let mut hasher = FxHasher::default();
    message_id.hash(&mut hasher);
    request_id.hash(&mut hasher);
    hasher.finish()
}

fn loaded_entry_matches_dedupe_key(
    entry: &LoadedEntry,
    message_id: &str,
    request_id: Option<&str>,
) -> bool {
    entry.data.message.id.as_deref() == Some(message_id)
        && entry.data.request_id.as_deref() == request_id
}

fn loaded_entry_matches_sidechain_dedupe_key(
    entry: &LoadedEntry,
    message_id: &str,
    candidate_is_sidechain: bool,
) -> bool {
    entry.data.message.id.as_deref() == Some(message_id)
        && (candidate_is_sidechain || is_sidechain_usage_entry(&entry.data))
}

fn is_sidechain_usage_entry(entry: &UsageEntry) -> bool {
    entry.is_sidechain == Some(true)
}

fn push_deduped_index(
    deduped_indexes: &mut FxHashMap<u64, SmallIndexVec>,
    hash: u64,
    index: usize,
) {
    let indexes = deduped_indexes.entry(hash).or_default();
    if !indexes.contains(&index) {
        indexes.push(index);
    }
}

// Claude can emit 1–9 fractional digits. Keep ccusage's fast path and its
// date/time/offset validation, normalizing only the fraction to milliseconds.
fn parse_claude_timestamp(value: &str) -> Option<TimestampMs> {
    if let Some(timestamp) = parse_ts_timestamp(value) {
        return Some(timestamp);
    }
    let bytes = value.as_bytes();
    if bytes.get(19) != Some(&b'.') {
        return None;
    }
    let zone_len = if value.ends_with('Z') { 1 } else { 6 };
    let (body, zone) = bytes.split_at(bytes.len() - zone_len);
    let fraction = body.get(20..)?;
    if !(1..=9).contains(&fraction.len()) || !fraction.iter().all(u8::is_ascii_digit) {
        return None;
    }

    // YYYY-MM-DDTHH:MM:SS.sss followed by Z or ±HH:MM. Truncate without
    // rounding across midnight, and right-pad tenths and hundredths.
    let mut normalized = [b'0'; 29];
    let keep = 20 + fraction.len().min(3);
    normalized[..keep].copy_from_slice(&body[..keep]);
    normalized[23..23 + zone_len].copy_from_slice(zone);
    parse_ts_timestamp(std::str::from_utf8(&normalized[..23 + zone_len]).ok()?)
}

fn read_usage_file(
    path: &Path,
    tz: Option<&JiffTimeZone>,
    mode: CostMode,
    pricing: Option<&PricingMap>,
) -> LoadedFile {
    let project: Arc<str> = Arc::from(extract_project(path));
    let (session_id, project_path) = extract_session_parts(path);
    let session_id: Arc<str> = Arc::from(session_id);
    let project_path: Arc<str> = Arc::from(project_path);
    let mut loaded_file = LoadedFile {
        timestamp: None,
        entries: Vec::new(),
    };
    let Ok(content) = fs::read(path) else {
        return loaded_file;
    };

    let usage_key = memmem::Finder::new(br#""usage""#);
    for line in byte_lines(&content) {
        if !has_usage_object(line, &usage_key) {
            continue;
        }
        if has_unsupported_null_field(line) {
            // Downstream (Coding Agent Monitor) 0002 patch: surface the skip.
            ccusage_core::load_context::record(ccusage_core::load_context::LoadDiag {
                agent: "claude",
                kind: ccusage_core::load_context::LoadDiagKind::CorruptRecord,
                file: Some(path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()),
                details: "record uses unsupported null fields; skipped".to_string(),
            });
            continue;
        }
        let Ok(data) = serde_json::from_slice::<UsageEntry>(line) else {
            // Downstream (Coding Agent Monitor) 0002 patch: surface the skip.
            ccusage_core::load_context::record(ccusage_core::load_context::LoadDiag {
                agent: "claude",
                kind: ccusage_core::load_context::LoadDiagKind::CorruptRecord,
                file: Some(path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()),
                details: "record is not valid JSON; skipped".to_string(),
            });
            continue;
        };
        let Some(timestamp) = parse_claude_timestamp(&data.timestamp) else {
            // Downstream (Coding Agent Monitor) 0002 patch: surface the skip.
            ccusage_core::load_context::record(ccusage_core::load_context::LoadDiag {
                agent: "claude",
                kind: ccusage_core::load_context::LoadDiagKind::CorruptRecord,
                file: Some(path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()),
                details: "record timestamp is unparseable; skipped".to_string(),
            });
            continue;
        };
        update_loaded_file_timestamp(&mut loaded_file, timestamp);
        if !is_valid_usage_entry(&data) {
            // Downstream (Coding Agent Monitor) 0002 patch: surface the skip.
            ccusage_core::load_context::record(ccusage_core::load_context::LoadDiag {
                agent: "claude",
                kind: ccusage_core::load_context::LoadDiagKind::CorruptRecord,
                file: Some(path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()),
                details: "record failed usage-entry validation; skipped".to_string(),
            });
            continue;
        }
        let date = format_date_tz(timestamp, tz);
        let cost = calculate_cost(&data, mode, pricing);
        let missing_pricing_model = missing_pricing_model_for_usage(
            data.message.model.as_deref(),
            data.message.usage,
            data.cost_usd,
            mode,
            pricing,
        );
        let usage_limit_reset_time =
            usage_limit_reset_time_from_line_bytes(line, data.is_api_error_message);
        let model = data.message.model.as_ref().and_then(|model| {
            if model == "<synthetic>" {
                None
            } else if matches!(data.message.usage.speed, Some(Speed::Fast)) {
                Some(suffix_string(model, "-fast"))
            } else {
                Some(model.clone())
            }
        });
        let entry = LoadedEntry {
            data,
            timestamp,
            date,
            project: Arc::clone(&project),
            session_id: Arc::clone(&session_id),
            project_path: Arc::clone(&project_path),
            cost,
            extra_total_tokens: 0,
            credits: None,
            message_count: None,
            model,
            usage_limit_reset_time,
            missing_pricing_model,
        };
        let mut advisor_entries = Vec::new();
        for (index, advisor) in advisor_usages_from_line(line).into_iter().enumerate() {
            let mut advisor_data = entry.data.clone();
            advisor_data.message.id = advisor_data
                .message
                .id
                .map(|message_id| format!("{message_id}:advisor:{index}"));
            advisor_data.message.model = Some(advisor.model.clone());
            advisor_data.message.usage = advisor.usage;
            advisor_data.cost_usd = None;
            let missing_pricing_model = missing_pricing_model_for_usage(
                Some(&advisor.model),
                advisor.usage,
                None,
                mode,
                pricing,
            );
            advisor_entries.push(LoadedEntry {
                data: advisor_data,
                timestamp,
                date: entry.date.clone(),
                project: Arc::clone(&project),
                session_id: Arc::clone(&session_id),
                project_path: Arc::clone(&project_path),
                cost: calculate_cost_for_usage(
                    Some(&advisor.model),
                    advisor.usage,
                    None,
                    mode,
                    pricing,
                ),
                extra_total_tokens: 0,
                credits: None,
                message_count: None,
                model: Some(advisor.model),
                usage_limit_reset_time,
                missing_pricing_model,
            });
        }
        loaded_file.entries.push(entry);
        loaded_file.entries.extend(advisor_entries);
    }
    loaded_file
}

#[derive(Debug, Deserialize)]
struct UsageIterationsEnvelope {
    message: UsageIterationsMessage,
}

#[derive(Debug, Deserialize)]
struct UsageIterationsMessage {
    usage: UsageIterations,
}

#[derive(Debug, Deserialize)]
struct UsageIterations {
    #[serde(default)]
    iterations: Vec<UsageIteration>,
}

#[derive(Debug, Deserialize)]
struct UsageIteration {
    #[serde(rename = "type")]
    kind: String,
    model: Option<String>,
    #[serde(flatten)]
    usage: TokenUsageRaw,
}

pub(crate) struct AdvisorUsage {
    model: String,
    usage: TokenUsageRaw,
}

pub(crate) fn advisor_usages_from_line(line: &[u8]) -> Vec<AdvisorUsage> {
    if memmem::find(line, br#""advisor_message""#).is_none() {
        return Vec::new();
    }
    let Ok(envelope) = serde_json::from_slice::<UsageIterationsEnvelope>(line) else {
        return Vec::new();
    };
    envelope
        .message
        .usage
        .iterations
        .into_iter()
        .filter_map(|iteration| {
            (iteration.kind == "advisor_message")
                .then_some(iteration.model)
                .flatten()
                .filter(|model| !model.is_empty())
                .map(|model| AdvisorUsage {
                    model,
                    usage: iteration.usage,
                })
        })
        .collect()
}

fn update_loaded_file_timestamp(loaded_file: &mut LoadedFile, timestamp: TimestampMs) {
    loaded_file.timestamp = Some(
        loaded_file
            .timestamp
            .map_or(timestamp, |current| current.min(timestamp)),
    );
}

fn is_valid_usage_entry(data: &UsageEntry) -> bool {
    if data
        .version
        .as_deref()
        .is_some_and(|version| !is_semver_prefix(version))
    {
        return false;
    }
    if data
        .session_id
        .as_deref()
        .is_some_and(|session_id| session_id.is_empty())
    {
        return false;
    }
    if data
        .request_id
        .as_deref()
        .is_some_and(|request_id| request_id.is_empty())
    {
        return false;
    }
    if data
        .message
        .id
        .as_deref()
        .is_some_and(|message_id| message_id.is_empty())
    {
        return false;
    }
    if data
        .message
        .model
        .as_deref()
        .is_some_and(|model| model.is_empty())
    {
        return false;
    }
    true
}

// CAM 0005: filter only for a potential object. Serde still checks its
// position and shape. Never strip whitespace from a transcript's strings.
fn has_usage_object(line: &[u8], key: &memmem::Finder<'_>) -> bool {
    key.find_iter(line).any(|i| {
        let tail = &line[i + key.needle().len()..];
        tail.trim_ascii_start()
            .strip_prefix(b":")
            .is_some_and(|value| value.trim_ascii_start().starts_with(b"{"))
    })
}

pub(crate) fn has_unsupported_null_field(line: &[u8]) -> bool {
    memmem::find_iter(line, b"null").any(|i| {
        let Some(key) = line[..i].trim_ascii_end().strip_suffix(b":") else {
            return false;
        };
        let Some(key) = key.trim_ascii_end().strip_suffix(b"\"") else {
            return false;
        };
        memchr::memrchr(b'"', key)
            .is_some_and(|start| is_unsupported_nullable_field(&key[start + 1..]))
    })
}

fn is_unsupported_nullable_field(field: &[u8]) -> bool {
    // Match the raw field bytes directly against the known set of fields that
    // are not allowed to be `null`. Comparing byte slices lets rustc dispatch on
    // length before comparing bytes, which avoids both UTF-8 validation and the
    // hash computation a `phf::Set` lookup would incur on every call.
    matches!(
        field,
        b"id"
            | b"cwd"
            | b"model"
            | b"speed"
            | b"costUSD"
            | b"version"
            | b"sessionId"
            | b"requestId"
            | b"isApiErrorMessage"
            | b"cache_read_input_tokens"
            | b"cache_creation_input_tokens"
    )
}

pub(crate) fn is_semver_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    if !consume_ascii_digits(bytes, &mut index) || bytes.get(index) != Some(&b'.') {
        return false;
    }
    index += 1;
    if !consume_ascii_digits(bytes, &mut index) || bytes.get(index) != Some(&b'.') {
        return false;
    }
    index += 1;
    bytes.get(index).is_some_and(u8::is_ascii_digit)
}

fn consume_ascii_digits(bytes: &[u8], index: &mut usize) -> bool {
    let start = *index;
    while bytes.get(*index).is_some_and(u8::is_ascii_digit) {
        *index += 1;
    }
    *index > start
}

#[doc(hidden)]
pub fn usage_limit_reset_time_from_line(
    line: &str,
    is_api_error_message: Option<bool>,
) -> Option<TimestampMs> {
    usage_limit_reset_time_from_line_bytes(line.as_bytes(), is_api_error_message)
}

fn usage_limit_reset_time_from_line_bytes(
    line: &[u8],
    is_api_error_message: Option<bool>,
) -> Option<TimestampMs> {
    if is_api_error_message != Some(true) {
        return None;
    }
    let marker = b"Claude AI usage limit reached";
    let marker_start = memmem::find(line, marker)?;
    let timestamp_start = memchr::memchr(b'|', &line[marker_start..])? + marker_start + 1;
    let timestamp_end = line[timestamp_start..]
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .map_or(line.len(), |offset| timestamp_start + offset);
    if timestamp_start == timestamp_end {
        return None;
    }
    let timestamp = std::str::from_utf8(&line[timestamp_start..timestamp_end])
        .ok()?
        .parse::<i64>()
        .ok()?;
    if timestamp <= 0 {
        return None;
    }
    TimestampMs::from_unix_seconds(timestamp)
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use super::{
        extract_session_parts, has_unsupported_null_field, paths::is_project_path_segment,
        push_deduped_entry, read_usage_file, usage_files,
    };
    use crate::{
        LoadedEntry, PricingMap, TimestampMs, TokenUsageRaw, UsageEntry, UsageMessage,
        cli::CostMode,
    };
    use ccusage_test_support::fs_fixture;

    #[test]
    fn limits_usage_file_discovery_to_requested_project() {
        let fixture = fs_fixture!({
            "projects/project-a/session-a/a.jsonl": "{}",
            "projects/project-b/session-b/b.jsonl": "{}",
        });

        let files = usage_files(&[fixture.root().to_path_buf()], Some("project-a"));

        assert_eq!(files.len(), 1);
        assert!(files[0].to_string_lossy().contains("project-a"));
    }

    #[test]
    fn falls_back_to_full_discovery_for_non_segment_project_filter() {
        let fixture = fs_fixture!({
            "projects/project-a/session-a/a.jsonl": "{}",
            "projects/project-b/session-b/b.jsonl": "{}",
        });

        let files = usage_files(&[fixture.root().to_path_buf()], Some("project-a/session-a"));

        assert_eq!(files.len(), 2);
    }

    #[test]
    fn rejects_dot_segments_as_project_path_segments() {
        assert!(!is_project_path_segment(""));
        assert!(!is_project_path_segment("."));
        assert!(!is_project_path_segment(".."));
        assert!(!is_project_path_segment("project-a/session-a"));
        assert!(!is_project_path_segment("project-a\\session-a"));
        assert!(is_project_path_segment("project-a"));
    }

    #[test]
    fn extracts_file_session_from_modern_claude_project_path() {
        let (session_id, project_path) = extract_session_parts(Path::new(
            "/home/me/.claude/projects/project-a/session-a.jsonl",
        ));

        assert_eq!(session_id, "session-a");
        assert_eq!(project_path, "project-a");
    }

    #[test]
    fn extracts_parent_session_from_nested_claude_project_path() {
        let (session_id, project_path) = extract_session_parts(Path::new(
            "/home/me/.claude/projects/project-a/session-a/chat.jsonl",
        ));

        assert_eq!(session_id, "session-a");
        assert_eq!(project_path, "project-a");
    }

    #[test]
    fn extracts_parent_session_from_claude_subagent_path() {
        let (session_id, project_path) = extract_session_parts(Path::new(
            "/home/me/.claude/projects/project-a/session-a/subagents/worker.jsonl",
        ));

        assert_eq!(session_id, "session-a");
        assert_eq!(project_path, "project-a");
    }

    #[test]
    fn rejects_null_schema_fields_like_typescript_loader() {
        assert!(has_unsupported_null_field(
            br#"{"message":{"model" : null,"usage" : {"input_tokens":0}}}"#
        ));
        assert!(has_unsupported_null_field(
            br#"{"message":{"usage":{"speed":null}}}"#
        ));
        assert!(has_unsupported_null_field(
            br#"{"message":{"model":null,"usage":{"input_tokens":0}}}"#
        ));
        assert!(has_unsupported_null_field(
            br#"{"sessionId":null,"message":{"usage":{"input_tokens":0}}}"#
        ));
    }

    #[test]
    fn allows_null_content_like_typescript_loader() {
        assert!(!has_unsupported_null_field(
            br#"{"message":{"content":null,"usage":{"input_tokens":0}}}"#
        ));
    }

    #[test]
    fn reads_spaced_usage_without_treating_message_content_as_a_record() {
        let fixture = fs_fixture!({
            "projects/project-a/session-a/chat.jsonl": r#"{"message":{"content":"example \"usage\": {"}}
{"timestamp":"2026-05-22T02:34:40.000Z","sessionId":"session-a","message":{"id":"m","model":"main","usage" : {"input_tokens":1,"output_tokens":2}},"requestId":"r","costUSD":1.23}"#,
        });
        let file = fixture.path("projects/project-a/session-a/chat.jsonl");
        let loaded = read_usage_file(&file, None, CostMode::Auto, None);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].cost, 1.23);
    }

    #[test]
    fn claude_timestamp_preserves_whole_milliseconds_across_precisions_and_offsets() {
        for (fraction, millis) in [
            ("", 0),
            (".3", 300),
            (".34", 340),
            (".341", 341),
            (".3419", 341),
            (".34199", 341),
            (".341553", 341),
            (".3419999", 341),
            (".34199999", 341),
            (".341999999", 341),
        ] {
            for (local, zone) in [
                ("1970-01-01T00:00:00", "Z"),
                ("1970-01-01T00:00:00", "+00:00"),
                ("1970-01-01T05:30:00", "+05:30"),
                ("1969-12-31T20:30:00", "-03:30"),
            ] {
                let line = format!(r#"{{"timestamp":"{local}{fraction}{zone}"}}"#);
                assert_eq!(
                    super::timestamp_from_line(&line),
                    Some(TimestampMs::from_millis(millis)),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn claude_timestamp_rejects_invalid_fraction_date_and_zone() {
        for timestamp in [
            "2026-12-27T07:38:14.Z",
            "2026-12-27T07:38:14.34155xZ",
            "2026-12-27T07:38:14.341５Z",
            "2026-12-27T07:38:14.1234567890Z",
            "2026-12-27T07:38:14.341553",
            "2026-12-27T07:38:14.341553+24:00",
            "2026-12-27T07:38:14.341553-00:60",
            "2026-12-27T07:38:14.341553Zjunk",
            "2026-02-29T07:38:14.341553Z",
            "2026-12-27T24:00:00.341553Z",
        ] {
            let line = format!(r#"{{"timestamp":"{timestamp}"}}"#);
            assert_eq!(super::timestamp_from_line(&line), None, "{timestamp}");
        }
    }

    #[test]
    fn claude_timestamp_does_not_merge_distinct_messages_in_the_same_millisecond() {
        let fixture = fs_fixture!({
            "projects/project-a/chat.jsonl": r#"{"timestamp":"2026-12-27T07:38:14.341Z","requestId":"r","message":{"id":"m","usage":{"input_tokens":1,"output_tokens":2}}}
{"timestamp":"2026-12-27T07:38:14.341553Z","requestId":"r","message":{"id":"m","usage":{"input_tokens":100,"output_tokens":10}}}
{"timestamp":"2026-12-27T07:38:14.341554+00:00","requestId":"r","message":{"id":"n","usage":{"input_tokens":3,"output_tokens":4}}}"#,
        });
        let file = fixture.path("projects/project-a/chat.jsonl");
        let loaded = read_usage_file(&file, None, CostMode::Display, None);
        assert_eq!(loaded.entries.len(), 3);
        let mut indexes = Default::default();
        let mut deduped = Vec::new();
        for entry in loaded.entries {
            push_deduped_entry(entry, &mut indexes, &mut deduped);
        }
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].timestamp, deduped[1].timestamp);
        assert_eq!(deduped[0].data.message.usage.input_tokens, 100);
        assert_eq!(deduped[1].data.message.usage.input_tokens, 3);
    }

    #[test]
    fn calculates_advisor_cost_with_the_advisor_model() {
        let fixture = fs_fixture!({
            "projects/project-a/session-a/chat.jsonl": r#"{"timestamp":"2026-05-22T02:34:40.000Z","version":"1.2.3","sessionId":"session-a","message":{"id":"msg-parent","model":"main-model","usage":{"input_tokens":1,"output_tokens":2,"iterations":[{"type":"advisor_message","model":"advisor-model","input_tokens":10,"output_tokens":2,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}]}},"requestId":"req-parent","costUSD":1.23}"#,
        });
        let mut pricing = PricingMap::default();
        pricing.load_json(
            r#"{
                "main-model": {
                    "input_cost_per_token": 100,
                    "output_cost_per_token": 100
                },
                "advisor-model": {
                    "input_cost_per_token": 2,
                    "output_cost_per_token": 3
                }
            }"#,
        );

        let loaded = read_usage_file(
            &fixture.path("projects/project-a/session-a/chat.jsonl"),
            None,
            CostMode::Auto,
            Some(&pricing),
        );

        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.entries[0].cost, 1.23);
        assert_eq!(loaded.entries[1].model.as_deref(), Some("advisor-model"));
        assert_eq!(loaded.entries[1].cost, 26.0);
    }

    #[test]
    fn keeps_parent_usage_when_sidechain_replays_message_with_new_request_id() {
        let mut deduped_indexes = Default::default();
        let mut deduped = Vec::new();

        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-parent",
                request_id: "req-parent",
                is_sidechain: false,
                cache_read_tokens: 20,
                output_tokens: 10,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );
        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-parent",
                request_id: "req-sidechain-replay",
                is_sidechain: true,
                cache_read_tokens: 50_000,
                output_tokens: 10,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );
        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-sidechain-answer",
                request_id: "req-sidechain-answer",
                is_sidechain: true,
                cache_read_tokens: 700,
                output_tokens: 30,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );

        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].data.message.id.as_deref(), Some("msg-parent"));
        assert_eq!(deduped[0].data.request_id.as_deref(), Some("req-parent"));
        assert_eq!(deduped[0].data.message.usage.cache_read_input_tokens, 20);
        assert_eq!(
            deduped[1].data.message.id.as_deref(),
            Some("msg-sidechain-answer")
        );
        assert_eq!(deduped[1].data.message.usage.cache_read_input_tokens, 700);
    }

    #[test]
    fn refreshes_dedupe_indexes_when_parent_replaces_sidechain_replay() {
        let mut deduped_indexes = Default::default();
        let mut deduped = Vec::new();

        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-parent",
                request_id: "req-sidechain-replay",
                is_sidechain: true,
                cache_read_tokens: 50_000,
                output_tokens: 10,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );
        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-parent",
                request_id: "req-parent",
                is_sidechain: false,
                cache_read_tokens: 20,
                output_tokens: 10,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );
        push_deduped_entry(
            loaded_usage_entry(UsageEntryFixture {
                message_id: "msg-parent",
                request_id: "req-parent",
                is_sidechain: false,
                cache_read_tokens: 5,
                output_tokens: 5,
            }),
            &mut deduped_indexes,
            &mut deduped,
        );

        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].data.request_id.as_deref(), Some("req-parent"));
        assert_eq!(deduped[0].data.message.usage.cache_read_input_tokens, 20);
    }

    struct UsageEntryFixture {
        message_id: &'static str,
        request_id: &'static str,
        is_sidechain: bool,
        cache_read_tokens: u64,
        output_tokens: u64,
    }

    fn loaded_usage_entry(fixture: UsageEntryFixture) -> LoadedEntry {
        LoadedEntry {
            data: UsageEntry {
                session_id: Some("session-a".to_string()),
                timestamp: "2026-03-29T07:00:00.000Z".to_string(),
                version: Some("1.0.0".to_string()),
                message: UsageMessage {
                    usage: TokenUsageRaw {
                        input_tokens: 0,
                        output_tokens: fixture.output_tokens,
                        cache_creation_input_tokens: 0,
                        cache_read_input_tokens: fixture.cache_read_tokens,
                        speed: None,
                        cache_creation: None,
                    },
                    model: Some("claude-sonnet-4-20250514".to_string()),
                    id: Some(fixture.message_id.to_string()),
                },
                cost_usd: None,
                request_id: Some(fixture.request_id.to_string()),
                is_api_error_message: None,
                is_sidechain: Some(fixture.is_sidechain),
            },
            timestamp: TimestampMs::from_millis(1_775_000_000_000),
            date: "2026-03-29".to_string(),
            project: Arc::from("project-a"),
            session_id: Arc::from("session-a"),
            project_path: Arc::from("project-a"),
            cost: 0.0,
            extra_total_tokens: 0,
            credits: None,
            message_count: None,
            model: Some("claude-sonnet-4-20250514".to_string()),
            usage_limit_reset_time: None,
            missing_pricing_model: None,
        }
    }
}
