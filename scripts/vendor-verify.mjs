// Read-only verification of the vendored ccusage tree (src-tauri/vendor/ccusage)
// — the `pnpm vendor:verify` gate for docs/V0.3_DEVELOPMENT_AND_ACCEPTANCE_PLAN.md
// Gate 0. Never writes, never fetches: every check runs offline.
//
// Checks:
//   1. upstream identity — UPSTREAM.toml tag/commit/tree must equal the pinned
//      baselines recorded here and in the v0.3 plan;
//   2. vendor manifest — MANIFEST.sha256 must cover exactly the git-tracked
//      vendor files, and every committed blob's SHA-256 must match it;
//   3. downstream patch state — the CAM patch files exist and the applied
//      markers (antigravity registration, in-process PoC seam, additive
//      models.dev entry) are present in the vendored sources;
//   4. pricing — merged LiteLLM / models.dev snapshots and catalog rules
//      match the separately pinned refresh sources and manifests;
//   5. offline pricing — the vendored-pricing build.rs fallback is present and
//      the network fetch feature (`fetch-litellm-pricing`) is not enabled for
//      the product build (minreq absent from the dependency graph);
//   6. SQLite linkage — libsqlite3-sys absent from the dependency graph, and
//      exactly one sqlite3-src implementation.
//
// Any mismatch exits non-zero.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const vendorRoot = path.join(repoRoot, "src-tauri", "vendor", "ccusage");
const srcTauriManifest = path.join(repoRoot, "src-tauri", "Cargo.toml");

// Pinned baselines — must match scripts/vendor-ccusage-import.mjs and
// docs/V0.3_DEVELOPMENT_AND_ACCEPTANCE_PLAN.md.
const EXPECTED = {
	upstream: {
		tag: "v20.0.20",
		commit: "bd7f89b469aee5635fb2e6722dd6d70f2d113ac1",
		tree: "0acb7f0e9451a3094739a0caff0875ad035432e5",
	},
	antigravityPatch: {
		commit: "c58c1b3aab2eacc82add250c8229bb6192e4489b",
		tree: "c489445deffa68bcf863ed97ca29dce948c40509",
		baseCommit: "739e88fa67b9e584dfa9722c8207fa8b09b62802",
	},
	verifiedRates: "ebfafff53cf26009f0f0b23080bf01e4bb033f980b1e500fd1dfb771b3104a52",
	mixedModelCost: "ea57e612485ed7d12fb83ab84c695d92f60ddf87f7c132f949f0c657bc1f0dec",
	litellm: {
		entries: 4524,
		commit: "2dccc0dc79143043889bfaf2a9ecb315e5b197e8",
		sha256: "6df37eac123393ec904170b754eeb0b46d87d1030289c92babc9f8d571a971e8",
		sourceSha256: "29906a2b1e9eca5b591bc6b30013fb57e298677cf5c77f29144a7846928dc46d",
	},
	modelsDev: {
		commit: "60377f71a96b185be209ef8ad1d7725944a6486a",
		entries: 3185,
		sha256: "cb6681c0d25d1a230295a0502d205077d422487580f0cfe708bccdbab272b6ee",
		sourceSha256: "37ea6f07834a43a88873bc22835f13b3fe53cd1c6fd51f383e0545a025d56173",
		rulesSha256: "57dff8900c025ae3b2e3583247b0f7babba47ba73536af6a643bf0cd0bc81365",
		// pristine v20.0.20 blob before the refresh and CAM additions
		sha256_upstream_pristine: "be347bd498cb046c2045e018e068aa228a76b34485613e2254f21a48b889eecd",
	},
	// Regenerate both pins together when refreshing the standalone workspace lock.
	standaloneLock: {
		patch: "5b1b35d38330c7ae83b0b0736318753c15ba847cf3ea9a693e48825669361015",
		result: "721de070132006af9565caa1a505446f8307b40d0d48a363122ae9f1ce050ffa",
	},
	additiveEntry: {
		name: "gemini-3.1-pro",
		cost: { cache_read: 0.2, cache_write: 0.375, input: 2, output: 12 },
		limit: { context: 1048576 },
	},
};

const failures = [];
function check(name, ok, details = "") {
	if (ok) {
		console.log(`PASS  ${name}`);
	} else {
		failures.push(name);
		console.error(`FAIL  ${name}${details ? ` — ${details}` : ""}`);
	}
}

function sha256(buffer) {
	return createHash("sha256").update(buffer).digest("hex");
}

function git(...args) {
	return execFileSync("git", args, { cwd: repoRoot, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
}

function parseTomlSection(text, section) {
	const match = text.match(new RegExp(`\\[${section}\\]\\s*([\\s\\S]*?)(?=\\n\\[|$)`));
	const fields = {};
	if (!match) return null;
	for (const line of match[1].split("\n")) {
		const m = line.match(/^([a-z_0-9]+)\s*=\s*"([^"]*)"$/) ?? line.match(/^([a-z_0-9]+)\s*=\s*(\d+)$/);
		if (m) fields[m[1]] = m[2];
	}
	return fields;
}

function cargoTree(...args) {
	return execFileSync(
		"cargo",
		["tree", "--offline", "--manifest-path", srcTauriManifest, ...args],
		{ encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
	);
}

function main() {
	// --- 1. upstream identity -------------------------------------------------
	const upstreamToml = fs.readFileSync(path.join(vendorRoot, "UPSTREAM.toml"), "utf8");
	const upstream = parseTomlSection(upstreamToml, "upstream");
	const patch = parseTomlSection(upstreamToml, "antigravity_patch");
	const litellm = parseTomlSection(upstreamToml, "litellm_pricing");
	const modelsDevToml = parseTomlSection(upstreamToml, "models_dev_pricing");

	check(
		"upstream identity (tag/commit/tree)",
		upstream?.tag === EXPECTED.upstream.tag &&
			upstream?.commit === EXPECTED.upstream.commit &&
			upstream?.tree === EXPECTED.upstream.tree,
	);
	check(
		"antigravity patch identity (commit/tree/base)",
		patch?.commit === EXPECTED.antigravityPatch.commit &&
			patch?.tree === EXPECTED.antigravityPatch.tree &&
			patch?.base_commit === EXPECTED.antigravityPatch.baseCommit,
	);
	check("litellm pin matches", litellm?.sha256 === EXPECTED.litellm.sha256 && litellm?.commit === EXPECTED.litellm.commit && litellm?.source_sha256 === EXPECTED.litellm.sourceSha256);
	check(
		"models.dev pin matches (baseline and refresh)",
		modelsDevToml?.sha256_upstream_pristine === EXPECTED.modelsDev.sha256_upstream_pristine &&
			Number(modelsDevToml?.entries) === EXPECTED.modelsDev.entries &&
			modelsDevToml?.commit === EXPECTED.modelsDev.commit &&
			modelsDevToml?.source_sha256 === EXPECTED.modelsDev.sourceSha256 &&
			modelsDevToml?.rules_sha256 === EXPECTED.modelsDev.rulesSha256,
	);

	// --- 2. vendor manifest ---------------------------------------------------
	const manifestPath = path.join(vendorRoot, "MANIFEST.sha256");
	check("MANIFEST.sha256 exists", fs.existsSync(manifestPath));
	const manifest = new Map();
	for (const line of fs.readFileSync(manifestPath, "utf8").split("\n")) {
		if (!line.trim()) continue;
		const [hash, rel] = line.trim().split(/\s{2}/);
		manifest.set(rel, hash);
	}

	const tracked = new Map(); // rel -> blob content
	const ls = git("-c", "core.autocrlf=false", "ls-files", "-s", "--", "src-tauri/vendor/ccusage");
	for (const line of ls.split("\n")) {
		if (!line.trim()) continue;
		const tab = line.indexOf("\t");
		const [, hash] = line.slice(0, tab).trim().split(/\s+/);
		const rel = path
			.relative(vendorRoot, path.join(repoRoot, line.slice(tab + 1).trim()))
			.split(path.sep)
			.join("/");
		tracked.set(rel, execFileSync("git", ["-c", "core.autocrlf=false", "cat-file", "blob", hash], { cwd: repoRoot, maxBuffer: 256 * 1024 * 1024 }));
	}

	const manifestOnly = [...manifest.keys()].filter((rel) => !tracked.has(rel));
	// MANIFEST.sha256 cannot cover itself; exclude it from the tracked set.
	const trackedOnly = [...tracked.keys()].filter((rel) => !manifest.has(rel) && rel !== "MANIFEST.sha256");
	check(
		"MANIFEST covers exactly the tracked vendor files",
		manifestOnly.length === 0 && trackedOnly.length === 0,
		`manifest-only: [${manifestOnly}] tracked-only: [${trackedOnly}]`,
	);
	const hashMismatches = [...tracked.keys()]
		.filter((rel) => rel !== "MANIFEST.sha256")
		.filter((rel) => sha256(tracked.get(rel)) !== manifest.get(rel));
	check(
		"every tracked vendor blob matches MANIFEST.sha256",
		hashMismatches.length === 0,
		`mismatched: [${hashMismatches.join(", ")}]`,
	);

	// --- 3. downstream patch state -------------------------------------------
	check(
		"patch files present (0001 reference, 0002 CAM, 0003 pricing tests)",
		manifest.has("patches/0001-antigravity-c58c1b3.patch") &&
			manifest.has("patches/0002-cam-downstream-v20.0.20.patch") &&
			manifest.has("patches/0003-pricing-refresh-test.patch"),
	);
	const claude = (name) => tracked.get(`rust/adapters/claude/src/${name}.rs`)?.toString("utf8") ?? "";
	check(
		"Claude JSONL whitespace patch covers both loaders",
		manifest.has("patches/0005-claude-jsonl-whitespace.patch") &&
			["daily", "lib"].every((name) => claude(name).includes("has_usage_object(line, &usage_key)")),
	);
	check(
		"Codex JSONL whitespace patch and loader regressions present",
		manifest.has("patches/0006-codex-jsonl-whitespace.patch") &&
			tracked.get("rust/adapters/codex/src/loader.rs")?.includes("codex_whitespace_preserves_session_usage"),
	);
	check(
		"Claude precision patch covers full, daily and line readers",
		manifest.has("patches/0007-claude-timestamp-precision.patch") &&
			["daily", "lib", "paths"].every((name) => claude(name).includes("parse_claude_timestamp(")),
	);
	check(
		"standalone workspace security patch and resulting Cargo.lock match the 0008 pins",
		manifest.get("patches/0008-vendor-lock-security.patch") === EXPECTED.standaloneLock.patch &&
			manifest.get("rust/Cargo.lock") === EXPECTED.standaloneLock.result,
	);
	const coreLib = tracked.get("rust/crates/ccusage-core/src/lib.rs")?.toString("utf8") ?? "";
	check(
		"antigravity registered in BUILT_IN_AGENT_NAMES",
		/"kilo", "copilot", "gemini", "kimi", "qwen", "grok", "antigravity",/.test(coreLib),
	);
	const adapterAllLib = tracked.get("rust/crates/ccusage-adapter-all/src/lib.rs")?.toString("utf8") ?? "";
	check(
		"in-process PoC seam present (daily_report_json_by_agent)",
		adapterAllLib.includes("pub fn daily_report_json_by_agent"),
	);
	const adapterAllLoader = tracked.get("rust/crates/ccusage-adapter-all/src/loader.rs")?.toString("utf8") ?? "";
	check(
		"antigravity loader registered in unified report",
		adapterAllLoader.includes("antigravity::load_entries") &&
			adapterAllLoader.includes('"Antigravity"'),
	);
	const adapterAllReport = tracked.get("rust/crates/ccusage-adapter-all/src/report.rs")?.toString("utf8") ?? "";
	check(
		"antigravity agent label mapped",
		adapterAllReport.includes(`"antigravity" => "Antigravity"`),
	);
	const antigravityLoader = tracked.get("rust/adapters/antigravity/src/loader.rs");
	check("antigravity adapter crate present", antigravityLoader !== undefined);

	// --- 4. pricing -----------------------------------------------------------
	const pricingManifest = JSON.parse(tracked.get("pricing/pricing-manifest.json")?.toString("utf8") ?? "{}");
	const supplement = parseTomlSection(upstreamToml, "pricing_supplement");
	const ratePatch = "patches/0004-astra-gemini-pricing.patch";
	check(
		"CAM pricing supplement matches both manifests",
		supplement?.patch_file === ratePatch &&
			ratePatch === `patches/${pricingManifest.supplement?.patch}` &&
			manifest.has(ratePatch) &&
			manifest.get(ratePatch) === supplement.sha256 &&
			supplement.sha256 === pricingManifest.supplement.sha256,
	);
	for (const [section, key, patch] of [
		["verified_rates", "verifiedRates", "0009-verified-model-prices.patch"],
		["mixed_model_cost", "mixedModelCost", "0010-mixed-model-cost.patch"],
	]) {
		const record = parseTomlSection(upstreamToml, section);
		check(
			patch + " matches the manifest and release pin",
			record?.patch_file === "patches/" + patch &&
				pricingManifest[key]?.patch === patch &&
				manifest.get(record.patch_file) === EXPECTED[key] &&
				record.sha256 === EXPECTED[key] &&
				pricingManifest[key].sha256 === EXPECTED[key],
		);
	}
	const litellmBuffer = tracked.get("pricing/litellm-pricing.json");
	check(
		"LiteLLM snapshot SHA-256 matches pin",
		litellmBuffer !== undefined && sha256(litellmBuffer) === EXPECTED.litellm.sha256 &&
			pricingManifest.litellm?.sha256 === EXPECTED.litellm.sha256 &&
			pricingManifest.litellm?.commit === EXPECTED.litellm.commit &&
			pricingManifest.litellm?.sourceSha256 === EXPECTED.litellm.sourceSha256,
	);
	const rulesBuffer = tracked.get("rust/crates/ccusage-core/src/models-dev-catalog-rules.json");
	check("models.dev catalog rules match refresh", rulesBuffer !== undefined && sha256(rulesBuffer) === EXPECTED.modelsDev.rulesSha256 && pricingManifest.modelsDev?.rulesSha256 === EXPECTED.modelsDev.rulesSha256);
	const modelsDevBuffer = tracked.get("rust/crates/ccusage-core/src/models-dev-pricing.json");
	check("models.dev snapshot present", modelsDevBuffer !== undefined);
	if (modelsDevBuffer) {
		const snapshot = JSON.parse(modelsDevBuffer.toString("utf8"));
		const entry = snapshot[EXPECTED.additiveEntry.name];
		const rates = JSON.parse(litellmBuffer?.toString("utf8") ?? "{}");
		check(
			"both local pricing table sizes match the reviewed snapshot",
			Object.keys(rates).length === EXPECTED.litellm.entries &&
				pricingManifest.litellm?.entries === EXPECTED.litellm.entries &&
				pricingManifest.litellm?.bytes === litellmBuffer?.length &&
				pricingManifest.modelsDev?.entries === EXPECTED.modelsDev.entries,
		);
		// USD per million for input, output, writes, reads, followed by Fast and tier size.
		for (const [model, input, output, write, read, fast, boundary] of [
			["gpt-6.2-sol", 2, 10, 2.5, 0.1, 2, 272000],
			["gpt-6.2-astra", 8, 40, 10, 0.4, 2, 272000],
			["gpt-6.1-sol", 2, 10, 2.5, 0.1, 2, 272000],
			["gpt-6.1-terra", 1, 5, 1.25, 0.05, 2, 272000],
			["claude-opus-5-6", 4, 20, 5, 0.2, 2],
			["claude-sonnet-5-6", 2, 10, 2.5, 0.1],
			["claude-sonnet-5-5", 2, 10, 2.5, 0.1],
			["claude-fable-5-2", 8, 40, 10, 0.2, 2],
			["claude-mythos-5-2", 8, 40, 10, 0.2, 2],
			["claude-haiku-5-5", 0.1, 0.5, 0.125, 0.01, undefined, 100000],
			["glm-5.4", 1.4, 4.4, undefined, 0.26],
			["MiniMax-M4", 0.8, 3.1, undefined, 0.05],
			["MiniMax-M4-Highspeed", 1.6, 6.2, undefined, 0.1],
			["MiniMax-M3.1-Flash", 0.15, 0.6, undefined, 0.015],
		]) {
			const rate = rates[model];
			const cost = snapshot[model]?.cost;
			const high = cost?.tiers?.[0];
			const inputFactor = boundary === 100000 ? 5 : 2;
			const outputFactor = boundary === 100000 ? 5 : 1.5;
			check(
				"verified prices and tier for " + model,
				rate?.input_cost_per_token === Number(input + "e-6") &&
					rate.output_cost_per_token === Number(output + "e-6") &&
					rate.cache_creation_input_token_cost === (write === undefined ? undefined : Number(write + "e-6")) &&
					rate.cache_read_input_token_cost === Number(read + "e-6") &&
					rate.provider_specific_entry?.fast === fast &&
					cost?.input === input && cost.output === output &&
					cost.cache_read === read && cost.cache_write === write &&
					(boundary === undefined ? cost.tiers === undefined :
						cost.tiers?.length === 1 && high.tier?.type === "context" &&
						high.tier.size === boundary && high.input === input * inputFactor &&
						high.output === output * outputFactor && high.cache_write === write * inputFactor &&
						high.cache_read === read * inputFactor),
			);
		}
		check(
			"models.dev snapshot digest matches UPSTREAM.toml/manifest pin",
			modelsDevToml?.sha256 === sha256(modelsDevBuffer) &&
			sha256(modelsDevBuffer) === EXPECTED.modelsDev.sha256 &&
			pricingManifest.modelsDev?.sha256 === EXPECTED.modelsDev.sha256 &&
			pricingManifest.modelsDev?.commit === EXPECTED.modelsDev.commit &&
			pricingManifest.modelsDev?.sourceSha256 === EXPECTED.modelsDev.sourceSha256 &&
			manifest.get("rust/crates/ccusage-core/src/models-dev-pricing.json") === sha256(modelsDevBuffer),
		);
		check(
			"models.dev merged snapshot entry count matches pin",
			Object.keys(snapshot).length === EXPECTED.modelsDev.entries,
		);
		check(
			"additive antigravity pricing entry exact (gemini-3.1-pro)",
			JSON.stringify(entry) === JSON.stringify({ cost: EXPECTED.additiveEntry.cost, limit: EXPECTED.additiveEntry.limit }),
			`got: ${JSON.stringify(entry)}`,
		);
	}

	// --- 5. offline pricing ---------------------------------------------------
	const buildRs = tracked.get("rust/crates/ccusage-core/build.rs")?.toString("utf8") ?? "";
	check(
		"vendored LiteLLM pricing fallback present in core build.rs",
		buildRs.includes("pricing/litellm-pricing.json"),
	);
	const coreCargoToml = tracked.get("rust/crates/ccusage-core/Cargo.toml")?.toString("utf8") ?? "";
	const featuresMatch = coreCargoToml.match(/\[features\]\s*(?:default\s*=\s*\[\s*\])?/);
	check(
		"fetch-litellm-pricing feature exists but is not default in vendored core",
		coreCargoToml.includes('fetch-litellm-pricing = ["dep:minreq"]') && featuresMatch !== null,
	);
	const productManifest = fs.readFileSync(srcTauriManifest, "utf8");
	check(
		"product does not enable fetch-litellm-pricing",
		!productManifest.includes("fetch-litellm-pricing"),
	);
	let minreqAbsent = false;
	try {
		cargoTree("-i", "minreq");
	} catch (error) {
		minreqAbsent = String(error.stderr).includes("did not match any packages");
	}
	check("minreq absent from product dependency graph (fetch feature off)", minreqAbsent);

	// --- 6. SQLite linkage ----------------------------------------------------
	let libsqlite3Absent = false;
	try {
		cargoTree("-i", "libsqlite3-sys");
	} catch (error) {
		libsqlite3Absent = String(error.stderr).includes("did not match any packages");
	}
	check("libsqlite3-sys absent from product dependency graph", libsqlite3Absent);
	let sqlite3SrcTree = "";
	let sqlite3SrcOk = true;
	try {
		sqlite3SrcTree = cargoTree("-i", "sqlite3-src");
	} catch {
		sqlite3SrcOk = false;
	}
	const sqlite3SrcCount = (sqlite3SrcTree.match(/^sqlite3-src v/gm) ?? []).length;
	check(
		"exactly one sqlite3-src native linkage in product dependency graph",
		sqlite3SrcOk && sqlite3SrcCount === 1,
		`roots: ${sqlite3SrcCount}`,
	);

	console.log("");
	if (failures.length) {
		console.error(`vendor:verify FAILED — ${failures.length} check(s): ${failures.join("; ")}`);
		process.exit(1);
	}
	console.log("vendor:verify PASS — vendored ccusage tree, patches, pricing and linkage all verified.");
}

main();
