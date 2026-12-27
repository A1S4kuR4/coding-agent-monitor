use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::TimestampMs;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEntry {
    pub session_id: Option<String>,
    pub timestamp: String,
    pub version: Option<String>,
    pub message: UsageMessage,
    #[serde(rename = "costUSD")]
    pub cost_usd: Option<f64>,
    pub request_id: Option<String>,
    pub is_api_error_message: Option<bool>,
    pub is_sidechain: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UsageMessage {
    pub usage: TokenUsageRaw,
    pub model: Option<String>,
    pub id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct TokenUsageRaw {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
    pub speed: Option<Speed>,
    #[serde(default)]
    pub cache_creation: Option<CacheCreationRaw>,
}

impl TokenUsageRaw {
    pub fn cache_creation_token_count(&self) -> u64 {
        if let Some(b) = &self.cache_creation {
            b.ephemeral_5m_input_tokens + b.ephemeral_1h_input_tokens
        } else {
            self.cache_creation_input_tokens
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct CacheCreationRaw {
    #[serde(default)]
    pub(crate) ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    pub(crate) ephemeral_1h_input_tokens: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Standard,
    Fast,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCounts {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub(crate) extra_total_tokens: u64,
}

impl TokenCounts {
    pub fn add_usage(&mut self, usage: TokenUsageRaw) {
        self.input_tokens += usage.input_tokens;
        self.output_tokens += usage.output_tokens;
        self.cache_creation_tokens += usage.cache_creation_token_count();
        self.cache_read_tokens += usage.cache_read_input_tokens;
    }

    pub fn total(&self) -> u64 {
        self.input_tokens
            + self.output_tokens
            + self.cache_creation_tokens
            + self.cache_read_tokens
            + self.extra_total_tokens
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelBreakdown {
    pub model_name: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    // Downstream (Coding Agent Monitor) 0002 patch: serialized as the
    // reasoning-like token count (additive field).
    #[serde(rename = "reasoningTokens")]
    pub extra_total_tokens: u64,
    pub cost: f64,
    // Downstream (Coding Agent Monitor) 0002 patch: serialized so in-process
    // collectors can distinguish "priced at zero" from "no pricing entry"
    // (the product null-vs-zero cost contract). Upstream skips this field.
    pub missing_pricing: bool,
    // CAM 0010. Only mixed rows need additional evidence. In particular,
    // a priced zero cannot be recovered from an aggregate amount of zero.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_priced_usage: bool,
}

impl ModelBreakdown {
    fn includes_priced_usage(&self) -> bool {
        self.has_priced_usage
            || self.cost > 0.0
            || (!self.missing_pricing
                && (self.input_tokens > 0
                    || self.output_tokens > 0
                    || self.cache_creation_tokens > 0
                    || self.cache_read_tokens > 0
                    || self.extra_total_tokens > 0))
    }

    pub fn add_breakdown(&mut self, item: &Self) {
        let missing = self.missing_pricing || item.missing_pricing;
        self.has_priced_usage =
            missing && (self.includes_priced_usage() || item.includes_priced_usage());
        self.missing_pricing = missing;
        self.input_tokens += item.input_tokens;
        self.output_tokens += item.output_tokens;
        self.cache_creation_tokens += item.cache_creation_tokens;
        self.cache_read_tokens += item.cache_read_tokens;
        self.extra_total_tokens += item.extra_total_tokens;
        self.cost += item.cost;
    }
}

#[test]
fn cam_mixed_model_preserves_zero_without_counting_empty_entries() {
    let unpriced = ModelBreakdown {
        input_tokens: 3,
        missing_pricing: true,
        ..Default::default()
    };
    let free = ModelBreakdown {
        cache_read_tokens: 7,
        ..Default::default()
    };
    let mut empty = ModelBreakdown::default();
    empty.add_breakdown(&unpriced);
    assert!(
        serde_json::to_value(&empty)
            .unwrap()
            .get("hasPricedUsage")
            .is_none()
    );
    assert!(
        serde_json::to_value(&free)
            .unwrap()
            .get("hasPricedUsage")
            .is_none()
    );
    for (a, b) in [(&free, &unpriced), (&unpriced, &free)] {
        let mut mixed = a.clone();
        mixed.add_breakdown(b);
        let mut aggregate = ModelBreakdown::default();
        aggregate.add_breakdown(&mixed);
        let json = serde_json::to_value(aggregate).unwrap();
        assert_eq!(json["hasPricedUsage"], true);
        assert_eq!(json["missingPricing"], true);
        assert_eq!(json["cost"], 0.0);
        assert_eq!(json["inputTokens"], 3);
        assert_eq!(json["cacheReadTokens"], 7);
    }
    let mut partial = ModelBreakdown::default();
    partial.add_breakdown(&ModelBreakdown {
        cost: 0.000197,
        ..unpriced
    });
    assert!(partial.has_priced_usage && partial.missing_pricing);
}

#[derive(Debug, Clone)]
pub struct LoadedEntry {
    pub data: UsageEntry,
    pub timestamp: TimestampMs,
    pub date: String,
    pub project: Arc<str>,
    pub session_id: Arc<str>,
    pub project_path: Arc<str>,
    pub cost: f64,
    pub extra_total_tokens: u64,
    pub credits: Option<f64>,
    pub message_count: Option<u64>,
    pub model: Option<String>,
    pub usage_limit_reset_time: Option<TimestampMs>,
    pub missing_pricing_model: Option<String>,
}

#[derive(Debug)]
pub struct LoadedFile {
    pub timestamp: Option<TimestampMs>,
    pub entries: Vec<LoadedEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub month: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_activity: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    #[serde(skip_serializing)]
    pub extra_total_tokens: u64,
    pub total_cost: f64,
    pub credits: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_count: Option<u64>,
    pub models_used: Vec<String>,
    pub model_breakdowns: Vec<ModelBreakdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<Vec<String>>,
}

impl UsageSummary {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            + self.output_tokens
            + self.cache_creation_tokens
            + self.cache_read_tokens
            + self.extra_total_tokens
    }
}
