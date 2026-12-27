"""Exercise CAM worker prices against fixed synthetic JSONL, without starting the UI.

Run with python -I -B scripts/pricing-acceptance.py --exe PATH --sha256 HASH
Use --observe to print baseline results without asserting candidate prices.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

SOL = "gpt-6.2-sol"
ASTRA = "gpt-6.3-astra"
UNPRICED = "cam-unknown-precision-test"
DAY = "2026-12-27"


def check(ok, label):
    if not ok:
        raise RuntimeError(label)


def codex(model, total=500, read=0, fast=False, out=20, reasoning=0):
    return [
        dict(timestamp=DAY + "T03:00:00Z", type="event_msg",
             payload=dict(type="thread_settings_applied",
                          thread_settings=dict(service_tier="priority" if fast else "default"))),
        dict(timestamp=DAY + "T03:00:01Z", type="event_msg",
             payload=dict(type="token_count", info=dict(model=model, last_token_usage=dict(
                 input_tokens=total, cached_input_tokens=read, output_tokens=out,
                 reasoning_output_tokens=reasoning, total_tokens=total + out)))),
    ]


def claude(model, total=500, read=0, write=0, hour=0):
    usage = dict(input_tokens=total, output_tokens=20, cache_read_input_tokens=read,
                 cache_creation_input_tokens=write+hour)
    if hour:
        usage["cache_creation"] = dict(ephemeral_5m_input_tokens=write, ephemeral_1h_input_tokens=hour)
    return [dict(timestamp=DAY + "T02:00:00Z", sessionId="test", requestId="test",
                 message=dict(model=model, id="m1", usage=usage))]


def run(exe, env, home, label, agent, records, days):
    root = home / label
    folder = root / ("sessions" if agent == "codex" else "projects/test")
    folder.mkdir(parents=True)
    for index, group in enumerate(records):
        data = "".join(json.dumps(item) + "\n" for item in group)
        (folder / f"synthetic-{index}.jsonl").write_text(data, encoding="utf8")
    request = dict(version=1, request_id=label, timezone="UTC",
                   window=dict(start_inclusive="2026-12-21" if days == 7 else "2026-11-28",
                               end_inclusive=DAY),
                   agents=[dict(agent=agent, source=dict(kind="paths", roots=[str(root)]))])
    p = subprocess.run([exe, "--cam-internal-collector-worker-v1"], env=env, cwd=home,
                       input=json.dumps(request).encode(), capture_output=True, timeout=30,
                       creationflags=subprocess.CREATE_NO_WINDOW)
    check(p.returncode == 0, label + ": worker failed")
    response = json.loads(p.stdout)
    check(response["request_id"] == label and not response.get("fatal_error"), label)
    result, = response["agents"]
    check(result["agent"] == agent and result["status"] == "ok", label)
    report = result["report"]
    # CAM preserves the source total and reports overlapping reasoning buckets.
    diagnostics = [d["kind"] for d in report.get("diagnostics", [])]
    expected = ["invariant_violation"] if label.startswith("overlap-") else []
    check(diagnostics == expected, f"{label}: diagnostics {diagnostics}")
    row, = report["records"]
    check(row["date"] == DAY and row["agent"] == agent, label)
    return (int(row["total_tokens"]), None if row["cost_nano_usd"] is None else int(row["cost_nano_usd"]),
            sorted(row["models_missing_pricing"]))


def cases():
    # Explicit nanoUSD expectations. Input includes cache reads. SOL-01..10 each have 20 output tokens.
    for i, (total, read, fast, nano) in enumerate([
        (500, 0, False, 1200000), (500, 100, False, 1010000), (500, 500, False, 250000),
        (271999, 0, False, 544198000), (272000, 0, False, 544200000),
        (272001, 0, False, 1088304000), (272000, 1000, False, 542300000),
        (272001, 1000, False, 1084504000), (500, 0, True, 2400000),
        (272001, 1000, True, 2169008000),
    ], 1):
        yield f"SOL-{i:02}", "codex", [codex(SOL, total, read, fast)], (total+20, nano, [])
    yield "daily", "codex", [codex(SOL, 150000), codex(SOL, 160000)], (310040, 620400000, [])
    yield "mixed-tier", "codex", [codex(SOL), codex(SOL, 272001, 1000, True)], (272541, 2170208000, [])
    yield "overlap", "codex", [codex(SOL, reasoning=15)], (520, 1200000, [])
    separate = codex(SOL, reasoning=15)
    separate[1]["payload"]["info"]["last_token_usage"]["total_tokens"] += 15
    yield "separate", "codex", [separate], (535, 1200000, [])
    trio = [codex(ASTRA), codex("gpt-5.5"), codex(SOL)]
    yield "three", "codex", trio, (1560, 9100000, [])
    yield "partial", "codex", trio+[codex(UNPRICED)], (2080, 9100000, [UNPRICED])
    yield "unknown", "codex", [codex(UNPRICED)], (520, None, [UNPRICED])
    for name, price in [("gpt-6.1-sol", 1200000), ("gpt-6.2-astra", 4800000), ("gpt-6.1-terra", 600000),
                        ("gpt-6-luna", 60000), (ASTRA, 4800000), ("gpt-5.5", 3100000)]:
        yield name, "codex", [codex(name)], (520, price, [])
    for name, price in [("gpt-6.1-sol", 2169008000), ("gpt-6.2-astra", 8676032000),
                        ("gpt-6.1-terra", 1084504000)]:
        yield name+"-tier", "codex", [codex(name, 272001, 1000, True)], (272021, price, [])
    # These are model-lookup probes via a supported token format, not provider API calls.
    for name, price in [("glm-5.4", 674000), ("MiniMax-M4", 387000),
                        ("MiniMax-M4-Highspeed", 774000), ("MiniMax-M3.1-Flash", 73500),
                        ("gemini-4-carbon", 2020000), ("gemini-4-neon", 1515000)]:
        yield name, "codex", [codex(name, read=100)], (520, price, [])
    for name in ("gpt-6.2-sol-healthcare", "gpt-6.2-sol-extra", "gpt-6.2-astra-unverified"):
        yield name, "codex", [codex(name)], (520, None, [name])
    for agent in ("claude", "claude-desktop"):
        for name, price in [("claude-opus-5-6", 2400000), ("claude-sonnet-5-6", 1200000),
                            ("claude-sonnet-5-5", 1200000), ("claude-mythos-5-2", 4800000),
                            ("claude-fable-5-2", 4800000),
                            ("claude-haiku-5-5", 60000)]:
            yield agent+"-"+name, agent, [claude(name)], (520, price, [])
        for n, cost in [(100000, 10010000), (100001, 50050500)]:
            yield agent+str(n), agent, [claude("claude-haiku-5-5", n)], (n+20, cost, [])
        for amount, cost in [(0.0, 0), (0.125, 125000000)]:
            paid = claude(UNPRICED)
            paid[0].update(costUSD=amount, requestId="paid")
            paid[0]["message"]["id"] = "m2"
            yield agent+"-mixed-"+str(cost), agent, [paid+claude(UNPRICED)], (1040, cost, [UNPRICED])
        writes = claude("glm-5.4", 100, 50, 200)
        writes[0]["message"]["usage"]["output_tokens"] = 10
        yield agent+"-unknown-write", agent, [writes], (360, 197000, ["glm-5.4"])
        for size, cost in [(99900, 10001000), (99901, 50005500)]:
            yield agent+"-read-"+str(size), agent, [claude("claude-haiku-5-5", size, 100)], (size+120, cost, [])
        for name, cost in [("claude-opus-5-6", 4800000), ("claude-mythos-5-2", 9600000), ("claude-fable-5-2", 9600000)]:
            speed = claude(name)
            speed[0]["message"]["usage"]["speed"] = "fast"
            yield agent+"-fast-"+name, agent, [speed], (520, cost, [])
        yield agent+"-cache", agent, [claude("claude-opus-5-6", 500, 100, 200, 100)], (920, 4220000, [])


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--exe", type=Path, required=True)
    cli.add_argument("--sha256", required=True)
    cli.add_argument("--observe", action="store_true")
    args = cli.parse_args()
    exe = args.exe.resolve(strict=True)
    check(exe.name == "coding-agent-monitor.exe" and
          hashlib.sha256(exe.read_bytes()).hexdigest() == args.sha256.lower(), "unexpected worker")
    failures = []
    count = 0
    with tempfile.TemporaryDirectory(prefix="cam-synthetic-pricing-") as temp:
        env = {k: v for k, v in os.environ.items()
               if k.upper() in ("SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE")}
        env["PATH"] = str(Path(os.environ["SystemRoot"]) / "System32")
        env.update({k: temp for k in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
                                      "XDG_CONFIG_HOME", "XDG_DATA_HOME", "TEMP", "TMP")})
        for days in (7, 30):
            for key, agent, data, expected in cases():
                label = f"{key}-{days}"
                actual = run(exe, env, Path(temp), label, agent, data, days)
                count += 1
                if actual != expected:
                    failures.append(label)
                if days == 7 or actual != expected:
                    print(label, actual, "expected" if actual != expected else "", expected if actual != expected else "")
    print("requests", count, "differences", len(failures))
    if not args.observe:
        check(not failures, ", ".join(failures))


if __name__ == "__main__":
    main()
