# Downstream patches over vendored ccusage v20.0.20

Every deviation of the vendored tree
(`rust/` + `pricing/` + `UPSTREAM.toml` + this manifest) from pristine upstream
ccusage **v20.0.20** (`bd7f89b469aee5635fb2e6722dd6d70f2d113ac1`) is recorded
here. The parser and adapter baseline remains v20.0.20; the separate pricing
refresh below changes only the two snapshots, catalog rules and one price
assertion. See [UPSTREAM.toml](UPSTREAM.toml) for the pinned inputs.

Verification state at the time of writing: `cargo test --workspace` in
`rust/` passes — 482 passed, 0 failed (2 ignored), including all upstream
adapter/pricing tests.

---

## 0001 — Antigravity adapter port (PR #1487)

- **Source**: closed, unmerged downstream patch
  https://github.com/ccusage/ccusage/pull/1487 — fork
  `sambitcreate/ccusage` commit `c58c1b3aab2eacc82add250c8229bb6192e4489b`,
  based on ccusage `739e88fa67b9e584dfa9722c8207fa8b09b62802`
  (v20.0.18-era **monolithic** `rust/crates/ccusage` crate). Original patch
  file kept verbatim at `patches/0001-antigravity-c58c1b3.patch` for audit;
  the vendored tree is a **manual port**, not a `git apply` of that file.
- **License**: MIT (same as upstream).

### Files involved

| Path | Change |
| --- | --- |
| `rust/adapters/antigravity/` | **new crate** (from PR `rust/crates/ccusage/src/adapter/antigravity/{loader,parser,paths,proto,report}.rs` + `mod.rs` → `lib.rs`) |
| `rust/Cargo.toml` | workspace member via `adapters/*` glob + `ccusage-adapter-antigravity` in `[workspace.dependencies]` |
| `rust/Cargo.lock` | regenerated (new crate; entries for removed scope crates absent, see 0002) |
| `rust/crates/ccusage-core/src/lib.rs` | `"antigravity"` appended to `BUILT_IN_AGENT_NAMES` |
| `rust/crates/ccusage-adapter-all/Cargo.toml` | `ccusage-adapter-antigravity.workspace = true` |
| `rust/crates/ccusage-adapter-all/src/lib.rs` | re-export `pub use ccusage_adapter_antigravity as antigravity;` |
| `rust/crates/ccusage-adapter-all/src/loader.rs` | `AgentLoadSpec` registration (index 16) wiring `antigravity::load_entries` / `summarize_entries` |
| `rust/crates/ccusage-adapter-all/src/report.rs` | agent label `"antigravity" => "Antigravity"` |
| `rust/crates/ccusage-adapter-all/src/tests.rs` | `ANTIGRAVITY_DATA_DIR` added to the per-agent env-var table |
| `rust/crates/ccusage-core/src/models-dev-pricing.json` | pricing snapshot, see "Pricing snapshot strategy" below |

### Semantic differences vs the original patch

The PR targeted the v20.0.18 single-crate layout; v20.0.20 split it into
`ccusage-core` + `adapters/*`. The port therefore:

1. **Module → crate.** `adapter/antigravity/mod.rs` becomes a standalone
   `adapters/antigravity` crate (`mod.rs` → `lib.rs`, own `Cargo.toml`).
   `pub(crate)` items used across what are now crate boundaries
   (`load_entries`, `summarize_entries`, `report_from_rows`,
   `summarize_entries`) were widened to `pub`; pure-internal items stayed
   `pub(crate)`.
2. **Imports/visibility rewritten to the split architecture.**
   `crate::{…}` monolith paths became explicit external imports:
   - `ccusage_core::{LoadedEntry, PricingMap, Result, debug_log, parse_tz, …}`
   - `ccusage_core::progress::{UsageLoadAgent, track_usage_load}` — the PR
     added an `Antigravity` variant to the monolith's `progress` enum; in the
     split layout the adapter passes `UsageLoadAgent("Antigravity")` as a
     newtype value instead (no core enum change needed).
   - `ccusage_adapter_common::{read_files_parallel, collect_files_with_extension}`
   - `ccusage_cli::{CostMode, SharedArgs}`
3. **`report.rs` reuses core's `agent_summary_json`.** The PR formatted agent
   rows by borrowing the opencode module's helper across the monolith
   (`super::super::opencode::agent_summary_json`). v20.0.20 moved that helper
   to `ccusage_core::agent_summary_json`; the port imports it from core, so
   the JSON row shape is produced by the shared core implementation exactly
   like every other adapter.
4. **Pricing snapshot: additive merge instead of wholesale replacement.**
   The PR replaced `models-dev-pricing.json` wholesale with a 448-entry
   Gemini-extended snapshot built on the older models.dev catalog. Applied
   verbatim on v20.0.20 that replacement **drops 1826 upstream entries** —
   among them the `gpt-5.6*` family with its long-context tier pricing,
   which broke the upstream test
   `ccusage_adapter_codex::tests::prices_gpt_5_6_long_context_usage_from_embedded_pricing`.
   The vendored tree instead keeps the **pristine v20.0.20 snapshot**
   (2274 entries, upstream blob SHA-256
   `be347bd498cb046c2045e018e068aa228a76b34485613e2254f21a48b889eecd`) and
   additively merges the single entry the Antigravity resolver needs and
   upstream lacks:
   - `gemini-3.1-pro` — `cost: {cache_read: 0.2, cache_write: 0.375,
     input: 2, output: 12}` ($/M), `limit.context: 1048576`; values taken
     unchanged from the PR snapshot.

   Final vendored file: 2275 entries, SHA-256
   `719203dac7ed169af7288449eb6dc0b89026fa4ebdb609b27eeb0c5adf98e528`
   (also recorded in `pricing/pricing-manifest.json`).

### Antigravity model aliases

`adapters/antigravity/src/parser.rs::resolve_model_name` maps raw Antigravity
model ids to LiteLLM-priced names. The following resolved names exist in
**neither** the upstream v20.0.20 snapshot nor the PR #1487 snapshot, so they
have no exact pricing entry in the v0.3 baseline:

- `gemini-3.5-flash-high`
- `gemini-3.5-flash-medium`
- `gemini-3.5-flash-extra-low`
- `gpt-oss-120b-medium`
- `gemini-3-flash-a`, `gemini-3-flash-b`, `gemini-3-flash-c`
  (resolved targets `gemini-3.5-flash-high` / pass-through raw ids)

The pricing resolver may match a base model for some of these variants. Any
variant still unresolved after that lookup yields a **null cost**, never a
fabricated `$0`. We do not assign an API price to an opaque variant merely
because its name looks similar to a public model.

---

## 0002 — Coding Agent Monitor (CAM) adaptations

Downstream-only changes with no upstream counterpart, required to consume the
vendored workspace as an in-process library inside this app.

### `rust/crates/ccusage-core/build.rs` — vendored pricing fallback

Upstream's build script fetches the LiteLLM pricing snapshot from the network
(`fetch_pricing_json()` driven by `flake.lock`) when the `fetch` feature path
is taken. CAM builds must work **offline and never panic on a missing env
var**, so the build script now prefers a vendored copy: it reads
`<vendor-root>/pricing/litellm-pricing.json` (pinned, SHA-256 recorded in
`pricing/pricing-manifest.json`) and only falls back to the upstream network
fetch if that file is absent. The `fetch` feature stays off for the product.

### `rust/crates/ccusage-adapter-all/src/lib.rs` — in-process collector entry point

New public function `daily_report_json_by_agent(&SharedArgs) -> Result<Value>`:
runs the unified loader (`load_rows(AgentReportKind::Daily, …)`) and returns
the same JSON shape `ccusage daily --json --by-agent` prints, without going
through the CLI parser, terminal rendering, or stdout. Callers set
`json: true`, `offline: true` (plus `timezone: Some("UTC")`) on `SharedArgs`.
`SharedArgs` / `AgentReportKind` imports were widened accordingly. This is
the seam the Gate 0 PoC test in `src-tauri/` exercises; the production
sidecar collection path is **not** switched to it by this patch series.

### `rust/crates/ccusage-core/src/types.rs` — serialize `missingPricing` on model breakdowns

Upstream keeps `ModelBreakdown::missing_pricing` behind
`#[serde(skip_serializing)]`, so a model with no pricing entry is
indistinguishable from a model priced at exactly $0 in the unified JSON
(both render `"cost": 0.0`). That breaks the CAM null-vs-zero cost contract.
The patch removes the skip attribute so each model breakdown serializes
`"missingPricing": true|false` (purely additive field). Downstream tests
updated accordingly (copilot/qwen inline JSON expectations, core insta
snapshots) — those hunks are part of this patch file.

### `rust/crates/ccusage-core/src/load_context.rs` + per-agent loader — structured in-process collection (Phase 1)

New core module `load_context`: load-scoped stores (process-global, cleared at
the start and drained at the end of every load; loads serialize behind a
mutex and run single-threaded) for:

- `LoadDiag { agent, kind, file, details }` — recoverable problems observed
  while loading (corrupt file, skipped record, SQLite open/query failure,
  unreadable source);
- `LoadFailure { kind, details }` — fatal failures with a machine-readable
  `LoadFailureKind` (`SourceUnavailable`, `InvalidConfig`, `Database`,
  `Internal`), so callers classify without matching error text;
- a per-load data-root override consulted by every adapter's path resolver
  before environment/default resolution.

`ccusage-adapter-all` gains `AgentLoadOutcome` and
`daily_report_for_agent(agent, root_override, shared)`: executes exactly one
agent's load spec (other agents' loaders are never constructed or run), maps
failures structurally, and returns diagnostics alongside the report.
`daily_report_json_by_agent` (the all-agents Gate 0 seam) is unchanged.

Consequences across adapters (all part of this patch file):

- every adapter's path resolver short-circuits to the explicit override when
  one is installed for its agent (`claude`, `codex` interpreted as CODEX_HOME
  homes, the rest as their env-var-equivalent roots);
- the claude root-validation failure raises a structured `SourceUnavailable`
  before returning the existing `CliError` (message unchanged for CLI users);
- "Failed …" skip sites in every adapter's loader additionally record a
  `LoadDiag` (kind `CorruptFile` or `DatabaseError`);
- the antigravity `gen_metadata` prepare-failure branch (previously silent)
  records a `DatabaseError` diagnostic;
- loader: `load_rows_filtered` executes a filtered spec list; unknown agent
  → `Failed(InvalidConfig)`.

### `rust/crates/ccusage-adapter-all/src/tests.rs` — per-agent loader tests

Five new tests (isolation from invalid other-agent roots, override beats
environment, structural claude failure, corrupt-database diagnostic,
unknown-agent failure) plus a local single-acquisition env guard — the
shared `isolated_agent_env` helper is unchanged.

### Import-scope filtering (part of the import, not upstream code)

Per `UPSTREAM.toml [import] scope`, the vendored workspace excludes the CLI
binary surface and non-essentials: `crates/ccusage-cli-parser`,
`crates/ccusage-config`, npm launcher, docs site, benchmarks. Consequences
visible in `rust/Cargo.toml` / `Cargo.lock`:
`ccusage-cli-parser`, `ccusage-config`, `mimalloc`, `schemars`, `ureq`
dropped from `[workspace.dependencies]`; the `ccusage-cli` library crate is
kept (adapters need `SharedArgs`/`CostMode`). `adapters/AGENTS.md` and
`adapters/CLAUDE.md` (upstream agent-guidance docs) are also excluded.

### Test-only assertion fix

`ccusage-core/src/pricing.rs` embedded-pricing test: upstream asserted
`pricing.find("claude-opus-5").is_none()`, but the v20.0.20 embedded
models.dev snapshot *does* price `claude-opus-5` (the upstream assertion was
written against an older snapshot). The vendored tree asserts
`pricing.find("claude-opus-6").is_none()` instead — same intent
(a model no source prices yet), satisfied by the actual pinned snapshot.

---

## Regression risk & upgrade path

- `scripts/vendor-ccusage-import.mjs` rebuilds the vendor tree from the pinned
  commits and **automatically re-applies this patch series** as
  `patches/0002-cam-downstream-v20.0.20.patch` for the v0.3 code baseline and
  `patches/0003-pricing-refresh-test.patch` for the changed rate assertion;
  the pinned data refresh is reproduced by the importer after patching. 0001 is the verbatim upstream PR diff,
  kept as an audit reference only — it does not apply to v20.0.20). Before
  swapping, the rebuild is byte-compared against the committed vendor blobs;
  any drift aborts the import. Direct code edits must therefore be folded
  into the patch series or the next rebuild will fail by design. Pricing
  refreshes update the importer pins and generated manifests together.
  `pnpm vendor:verify` re-checks the
  committed state offline at any time.
- The v0.3 code changes above are confined to `rust/crates/ccusage-core` +
  `rust/crates/ccusage-adapter-all` + the new `rust/adapters/antigravity`
  crate; no adapter behavior other than antigravity registration is touched.

### Line-level skip diagnostics + path sanitization (claude daily/session readers, antigravity)

- `adapters/claude/src/daily.rs` (the Daily aggregation reader) records a
  `CorruptRecord` diagnostic for skipped usage records (unsupported null
  fields, invalid JSON, unparseable timestamp) — previously fully silent.
- `adapters/claude/src/lib.rs` (session-path reader) gets the same wiring for
  parity between report kinds.
- Diagnostics record only the source file NAME in the structured `file` field
  (never the full local path), keeping error/diagnostic output free of
  unnecessary user paths.
- `adapters/antigravity/src/loader.rs` gen_metadata prepare-failure branch is
  likewise sanitized (file name only in the structured field).

## 0003 — Pinned pricing refresh (2026-09-23)

The ccusage parser remains at v20.0.20. Only its embedded pricing data was
refreshed from immutable source commits:

| Input | Commit | Source SHA-256 |
| --- | --- | --- |
| LiteLLM `model_prices_and_context_window.json` | `2dccc0dc79143043889bfaf2a9ecb315e5b197e8` | `29906a2b1e9eca5b591bc6b30013fb57e298677cf5c77f29144a7846928dc46d` |
| ccusage generated `models-dev-pricing.json` | `60377f71a96b185be209ef8ad1d7725944a6486a` | `37ea6f07834a43a88873bc22835f13b3fe53cd1c6fd51f383e0545a025d56173` |
| ccusage generated catalog rules | same ccusage commit | `57dff8900c025ae3b2e3583247b0f7babba47ba73536af6a643bf0cd0bc81365` |

The importer verifies these raw hashes, merges each new snapshot over the
v20.0.20 snapshot by exact key, preserves the refreshed source's formatting,
and appends the retained old keys in sorted order. New
rates win for a key present in both; 314 LiteLLM keys and 263 models.dev keys
absent from the refresh are retained for older local logs. The resulting
tables have 4,509 and 3,164 keys, respectively. Catalog rules are copied from
the same ccusage commit as the generated models.dev table. The generated
hashes and source details are in `pricing/pricing-manifest.json`.

`0003-pricing-refresh-test.patch` changes the Codex GPT-5.6 Sol long-context
assertion from $10/$1/$45 to $8/$0.80/$30 per million tokens, updates other
price-sensitive assertions, and checks offline rates for GPT-6 Sol, Gemini
3.8 Flash and Claude Opus 5.5. The refreshed
rate agrees with OpenAI's [GPT-5.6 Sol model page](https://developers.openai.com/api/docs/models/gpt-5.6-sol),
which describes the promotional price and 2× input / 1.5× output long-context
rates. This is an API-equivalent estimate, not a subscription charge.

## 0004 — Offline GPT-6.3 Astra and Gemini supplement (2026-12-20)

Apply `patches/0004-astra-gemini-pricing.patch` **after** both pinned snapshot
merges. It adds one LiteLLM-format key and seven models.dev-format keys.
No parser, upstream key, dependency, or network behavior changes. Both final
hashes and the supplement digest are recorded in the pricing manifest.

- [OpenAI](https://developers.openai.com/api/docs/models/gpt-6.3-astra) lists
  standard text rates, 30-minute cache writes, Fast (2×) and a whole-request
  tier above 272,000 input tokens. The primary map supplies Fast. The models.dev
  map supplies the tier boundary and rates to both Codex aggregation and pricing.
- [Google](https://aistudio.google.com/docs/pricing) lists standard text rates
  for Carbon, Neon, Hydrogen and Helium. Use exact-only keys, including
  `gemini-4-helium` for `gemini-helium` and `gemini-4-hydrogen-tiered-high`
  for Hydrogen. These [Antigravity](https://antigravity.google/docs/models/)
  names are reference-price mappings. Keep raw model IDs unchanged and do not
  extend these prices to arbitrary suffixes.

When refreshing upstream snapshots, recheck the supplement against the new
keys and provider rates. Remove superseded entries before regenerating the
patch. The history worker test covers the tier boundary and unknown models.

## 0005 — Claude JSONL key separators

Apply `0005-claude-jsonl-whitespace.patch` after the v0.5.2 pricing supplement.
Both Claude readers in `rust/adapters/claude/src/{lib,daily}.rs` prefiltered
on an exact compact delimiter. A space or tab could suppress a valid usage
record without diagnostics. Both readers now check for an object after the
key, allowing whitespace. Serde still parses each line. The existing null
field policy also applies to spaced values. Claude Desktop shares this loader.
The price files and v20.0.20 pins are unchanged.

On an upstream refresh, remove this patch only after both file readers,
the `claude_accuracy` integration suite, Desktop discovery and the mixed
format long-log benchmark pass without it. Keep the bad-row diagnostic,
duplicate and sidechain assertions.

## 0006 — Codex JSONL whitespace

Apply `0006-codex-jsonl-whitespace.patch` after 0005. The old prefilter
mistook a colon followed by whitespace for compact JSON and could skip a
whole event without a diagnostic. Inspect quoted type fields in a single
pass, allowing JSON whitespace on either side of the colon. Match the
headless usage key independently of the separator. The decoder still
validates nesting and event kind before counting. Keep the tests for mixed
large lines, context, service tier, replay and headless output on refresh.

## 0007 — Claude fractional seconds

Apply `0007-claude-timestamp-precision.patch` after 0006. The shared core
accepts whole seconds or milliseconds. In the Claude adapter only, handle
one through nine ASCII fractional digits. Pad short fractions on the right
and truncate sub-millisecond digits to preserve the date at midnight.
Reuse the core parser for calendar, clock and offset checks. The full,
daily and line readers use the same precision policy. Claude Desktop
shares the adapter. Other agents and both price snapshots are unchanged.

Before removing either patch, run the adapter tests and the product
`input_precision`, `claude_accuracy` and worker suites against the new
baseline. Verify both date ranges, overlapping days, invalid records,
estimated costs and duplicate handling. Rebuild with `--check-staged`
and rerun `pnpm vendor:verify`.

## 0008 — Standalone workspace dependency security update (2026-12-27)

Apply `0008-vendor-lock-security.patch` after 0007. It changes only the
vendored workspace's `rust/Cargo.lock`. The product has a separate
`src-tauri/Cargo.lock`. All adapter sources, Cargo manifests, price snapshots
and patches 0001–0007 retain their previous bytes.

| Crate | Previous | Locked | RustSec advisories (RUSTSEC-2026) or reason |
| --- | --- | --- | --- |
| serde_json | 1.0.151 | 1.0.157 | 0649, 0650, 0659 |
| rustls | 0.23.42 | 0.23.46 | 0285, 0346, 0348, 0349 |
| rustls-webpki | 0.103.13 | 0.103.16 | 0382 |
| webpki-roots | 1.0.9 | 1.0.10 | 0381 |
| rustix | 1.1.4 | 1.1.6 | 0486 (unsoundness warning) |
| serde, serde_core, serde_derive | 1.0.229 | 1.0.230 | Yanked versions |

The optional TLS chain requires `aws-lc-rs` 1.18 or newer. Cargo selected
`aws-lc-rs` 1.20.0 and `aws-lc-sys` 0.48.0, dropping `fs_extra` 1.3.0.
The default workspace features leave this TLS chain disabled.

On refresh, generate the lock diff relative to the post-0007 vendor root.
Update the two SHA-256 pins in `scripts/vendor-verify.mjs` and the vendor
manifest from LF Git blobs. Check `cargo metadata --locked --all-features`
in the standalone workspace, run the security audit and workspace tests,
then replay the import with `--check-staged` and run `pnpm vendor:verify`.

## 0009 — Direct API rates and exact identifiers (2026-12-27)

Apply `patches/0009-verified-model-prices.patch` after 0008. It adds 14
verified identifiers to both local tables. All earlier entries and catalog
rules stay pinned. LiteLLM prices are USD per token. The models.dev table
uses USD per million and supplies the complete-request thresholds to both
aggregation and billing. See `pricing/pricing-manifest.json` for source URLs.

- GPT-6.2 Sol and Astra, GPT-6.1 Sol and Terra. Above 272,000 input tokens, including
  cache reads, use 2× input/cache and 1.5× output for the entire request.
  Fast is 2×. The write rate is for 30 minutes. Codex logs without write
  counts cannot reconstruct cache writes or distinguish retention plans.
- Claude Opus 5.6, Fable 5.2 and Mythos 5.2 have 2× Fast rates. Sonnet 5.5 and 5.6 use
  standard rates. Haiku 5.5 applies 5× to the full request above 100,000
  input tokens, including reads and writes. Existing Claude code bills
  5-minute and 1-hour writes separately.
- GLM-5.4, MiniMax-M4, MiniMax-M4-Highspeed and MiniMax-M3.1-Flash use
  direct API input, output and cache-read prices. For unquoted writes the
  candidate adapters pass the write count into the shared missing-price
  check. Keep the priced subtotal and mark the model incomplete. Explicit
  recorded amounts still follow each adapter's own precedence rules.

Restrict these entries to exact identifiers. Upstream `exactOnly` still
allows punctuation substitutions and can disagree with aggregation about
the applicable threshold. No batch, Ultrafast, regional or hosted-service
multipliers are inferred. The embedded tables require no network refresh.

## 0010 — Mixed model evidence (2026-12-27)

Apply `patches/0010-mixed-model-cost.patch` after 0009. Share one model
breakdown merge operation across core summaries, Claude's daily path and
the unified adapter. A row with missing pricing emits `hasPricedUsage: true`
if it includes a known subtotal, including a priced zero with nonzero usage.
Empty rows provide no such evidence. The flag conveys no token percentage.
The complete and fully missing cases retain their old serialized shape.

Regenerate each patch from its own affected files against the preceding
state. Recompute the pricing manifests, verifier pins and LF blob manifest.
Test the isolated Rust workspace, replay with `--check-staged` and run
`pnpm vendor:verify` before accepting an update.
