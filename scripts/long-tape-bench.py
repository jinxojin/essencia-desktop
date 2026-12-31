#!/usr/bin/env python3
"""Long-audio Tape bench orchestrator (stdlib-only Python 3).

End-to-end driver for the headless bench: fetches missing fixtures with
`scripts/fetch-long-audio.py`, builds the `long_tape_bench` release binary
with `AWS_LC_SYS_USE_SYSTEM=0`, runs it over the manifest, and renders
`bench_out/long_tape_report.md` (scoreboard + per-speaker talk time + peak
RSS). `--compare run_a.json run_b.json` diffs two result JSONs;
`--self-test` validates the whole pipeline offline.

Usage:
    python3 scripts/long-tape-bench.py --self-test
    python3 scripts/long-tape-bench.py --skip-llm
    python3 scripts/long-tape-bench.py --compare bench_out/run_a.json bench_out/run_b.json
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = REPO_ROOT / "bench_fixtures/long_audio/manifest.json"
DEFAULT_OUT = REPO_ROOT / "bench_out"
DEFAULT_FETCHER = REPO_ROOT / "scripts/fetch-long-audio.py"
DEFAULT_BIN = REPO_ROOT / "target/release/long_tape_bench"
RESULTS_FILENAME = "long_tape_results.json"
REPORT_FILENAME = "long_tape_report.md"


class OrchestratorError(RuntimeError):
    """An orchestration step failed (fetch, build, or binary setup)."""


# --------------------------------------------------------------------------
# Result JSON helpers
# --------------------------------------------------------------------------


def load_results(path: Path) -> dict:
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as err:
        raise OrchestratorError(f"results file not found: {path}") from err
    except (json.JSONDecodeError, OSError) as err:
        raise OrchestratorError(f"results file unreadable ({path}): {err}") from err
    if not isinstance(payload, dict) or not isinstance(payload.get("fixtures"), list):
        raise OrchestratorError(f"{path} is not a long_tape_bench results file")
    return payload


def fmt(value, spec: str = "{:.1f}", suffix: str = "", missing: str = "—") -> str:
    if value is None:
        return missing
    try:
        return f"{spec.format(value)}{suffix}"
    except (TypeError, ValueError):
        return missing


def stage(fixture: dict, name: str) -> dict:
    value = fixture.get(name)
    return value if isinstance(value, dict) else {}


def render_report(report: dict) -> str:
    """Scoreboard + per-speaker talk time + peak RSS markdown."""
    engines = report.get("engines") if isinstance(report.get("engines"), dict) else {}
    host = report.get("host") if isinstance(report.get("host"), dict) else {}
    fixtures = report.get("fixtures") or []

    lines: list[str] = []
    lines.append("# Long-Audio Tape Bench Report")
    lines.append("")
    lines.append(f"- Generated: {report.get('generated_at', 'unknown')}")
    lines.append(
        f"- Host: {host.get('os', '?')} {host.get('arch', '?')} "
        f"(diarization threads: {host.get('threads', '?')})"
    )
    lines.append(
        f"- Whisper: {engines.get('whisper_backend', '?')} backend, "
        f"model {engines.get('whisper_model', '?')}"
    )
    lines.append(
        f"- Diarization: seg {engines.get('diarization_seg', '?')}, "
        f"emb {engines.get('diarization_emb', '?')}"
    )
    lines.append(
        f"- LLM: {engines.get('llm_model', '?')} at {engines.get('llm_base_url', '?')}"
        + (" (Stage 4 skipped)" if engines.get("skip_llm") else "")
    )
    lines.append("")
    lines.append("## Scoreboard")
    lines.append("")
    lines.append(
        "| Case | Dur | Whisper RTF | Diar RTF | Speakers (got/exp) | "
        "Unassigned % | Kind (got/exp) | Chunks | LLM Wall | Tasks | Status |"
    )
    lines.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for fixture in fixtures:
        lines.append("| " + " | ".join(scoreboard_cells(fixture)) + " |")
    lines.append("")

    failures = [f for f in fixtures if not f.get("pass")]
    if failures:
        lines.append("## Failures")
        lines.append("")
        for fixture in failures:
            lines.append(f"- **{fixture.get('id', '?')}**: {fixture.get('error') or 'unknown'}")
        lines.append("")

    lines.append("## Per-Speaker Talk Time")
    lines.append("")
    talk_found = False
    for fixture in fixtures:
        talk = stage(fixture, "diarization").get("speaker_talk_time_s")
        if not isinstance(talk, dict) or not talk:
            continue
        talk_found = True
        total = sum(v for v in talk.values() if isinstance(v, (int, float)))
        lines.append(f"### {fixture.get('id', '?')}")
        lines.append("")
        lines.append("| Speaker | Talk time | Share |")
        lines.append("|---|---|---|")
        for speaker, seconds in sorted(talk.items()):
            share = f"{100.0 * seconds / total:.1f}%" if total > 0 else "—"
            lines.append(f"| {speaker} | {fmt(seconds, suffix='s')} | {share} |")
        lines.append("")
    if not talk_found:
        lines.append("_No diarization talk-time data._")
        lines.append("")

    lines.append("## Peak RSS")
    lines.append("")
    peak_kb = report.get("peak_vm_hwm_kb")
    lines.append(f"- Suite peak VmHWM: {fmt_kb(peak_kb)}")
    for fixture in fixtures:
        lines.append(
            f"- {fixture.get('id', '?')}: {fmt_kb(fixture.get('vm_hwm_kb'))}"
        )
    lines.append("")
    return "\n".join(lines)


def fmt_kb(kilobytes) -> str:
    if not isinstance(kilobytes, (int, float)):
        return "—"
    return f"{kilobytes / 1024.0:.0f} MB ({kilobytes} kB)"


def scoreboard_cells(fixture: dict) -> list[str]:
    whisper = stage(fixture, "whisper")
    diar = stage(fixture, "diarization")
    llm = stage(fixture, "llm")
    expected_range = (
        f"{fixture.get('expected_speakers_min', '?')}-{fixture.get('expected_speakers_max', '?')}"
    )
    unassigned = diar.get("unassigned_ratio")
    unassigned_pct = (
        f"{100.0 * unassigned:.1f}%" if isinstance(unassigned, (int, float)) else "—"
    )
    got_kind = llm.get("got_kind") or "—"
    return [
        str(fixture.get("id", "?")),
        fmt(fixture.get("audio_duration_s"), "{:.0f}", "s"),
        fmt(whisper.get("whisper_rtf"), "{:.3f}"),
        fmt(diar.get("diarization_rtf"), "{:.3f}"),
        f"{diar.get('detected_speaker_count', '—')}/{expected_range}",
        unassigned_pct,
        f"{got_kind}/{fixture.get('expected_kind', '?')}",
        str(llm.get("map_chunk_count", "—")),
        fmt(llm.get("llm_wall_s"), "{:.1f}", "s"),
        str(llm.get("task_count", "—")),
        "ok" if fixture.get("pass") else "FAIL",
    ]


def compare_rows(left: dict, right: dict) -> list[str]:
    """Side-by-side rows for two result files, keyed by fixture id."""
    by_id = {
        fixture.get("id"): fixture
        for fixture in (left.get("fixtures") or []) + (right.get("fixtures") or [])
        if isinstance(fixture, dict) and fixture.get("id")
    }
    rows: list[str] = []
    for fixture_id in by_id:
        a = next((f for f in left.get("fixtures") or [] if f.get("id") == fixture_id), {})
        b = next((f for f in right.get("fixtures") or [] if f.get("id") == fixture_id), {})
        rows.append("| " + " | ".join(compare_cells(fixture_id, a, b)) + " |")
    return rows


def delta(a, b, digits: int = 3) -> str:
    if not isinstance(a, (int, float)) or not isinstance(b, (int, float)):
        return "—"
    return f"{b - a:+.{digits}f}"


def compare_cells(fixture_id: str, a: dict, b: dict) -> list[str]:
    ad, bd = stage(a, "diarization"), stage(b, "diarization")
    al, bl = stage(a, "llm"), stage(b, "llm")

    def pair(getter, digits: int = 3, suffix: str = ""):
        va, vb = getter(a), getter(b)
        spec = f"{{:.{digits}f}}"
        left = fmt(va, spec, suffix)
        right = fmt(vb, spec, suffix)
        return f"{left} → {right} ({delta(va, vb, digits)})"

    return [
        fixture_id,
        pair(lambda f: stage(f, "whisper").get("whisper_rtf")),
        pair(lambda f: stage(f, "diarization").get("diarization_rtf")),
        f"{ad.get('detected_speaker_count', '—')} → {bd.get('detected_speaker_count', '—')}",
        pair(
            lambda f: (
                100.0 * stage(f, "diarization").get("unassigned_ratio")
                if isinstance(stage(f, "diarization").get("unassigned_ratio"), (int, float))
                else None
            ),
            digits=1,
            suffix="%",
        ),
        f"{al.get('got_kind') or '—'} → {bl.get('got_kind') or '—'}",
        f"{al.get('map_chunk_count', '—')} → {bl.get('map_chunk_count', '—')}",
        pair(lambda f: stage(f, "llm").get("llm_wall_s"), digits=1, suffix="s"),
        f"{al.get('task_count', '—')} → {bl.get('task_count', '—')}",
        f"{'ok' if a.get('pass') else 'FAIL'} → {'ok' if b.get('pass') else 'FAIL'}",
    ]


def render_compare(left: dict, right: dict, left_name: str, right_name: str) -> str:
    lines = [
        "# Bench Comparison",
        "",
        f"- A: `{left_name}` (generated {left.get('generated_at', '?')})",
        f"- B: `{right_name}` (generated {right.get('generated_at', '?')})",
        "",
        "| Fixture | Whisper RTF (A → B, Δ) | Diar RTF (A → B, Δ) | Speakers | "
        "Unassigned % (A → B, Δ) | Kind | Chunks | LLM Wall (A → B, Δ) | Tasks | Status |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    lines.extend(compare_rows(left, right))
    lines.append("")
    return "\n".join(lines)


# --------------------------------------------------------------------------
# Command builders (pure — unit-testable offline)
# --------------------------------------------------------------------------


def build_fetch_command(
    fetcher: Path,
    out_dir: Path,
    duration_secs: int,
    categories: list[str] | None,
) -> list[str]:
    command = [
        sys.executable,
        str(fetcher),
        "--out",
        str(out_dir),
        "--duration-secs",
        str(duration_secs),
    ]
    if categories:
        command += ["--categories", *categories]
    return command


def build_binary_command(
    binary: Path,
    manifest: Path,
    out_dir: Path,
    threads: int,
    only: list[str] | None,
    skip_llm: bool,
    llm_base_url: str | None,
    llm_model: str | None,
    whisper_model: str | None,
    diarization_seg: str | None,
    diarization_emb: str | None,
) -> list[str]:
    command = [
        str(binary),
        "--manifest",
        str(manifest),
        "--out",
        str(out_dir),
        "--threads",
        str(threads),
    ]
    if only:
        command += ["--only", ",".join(only)]
    if skip_llm:
        command.append("--skip-llm")
    if llm_base_url:
        command += ["--llm-base-url", llm_base_url]
    if llm_model:
        command += ["--llm-model", llm_model]
    if whisper_model:
        command += ["--whisper-model", whisper_model]
    if diarization_seg:
        command += ["--diarization-seg", diarization_seg]
    if diarization_emb:
        command += ["--diarization-emb", diarization_emb]
    return command


DEFAULT_EXPECTED_KINDS = ("meeting", "lecture", "interview", "general")


def fixtures_needing_fetch(manifest: dict | None, only: list[str] | None) -> list[str]:
    """Fixture ids/kinds whose WAV is missing (all requested when no manifest)."""
    if manifest is None:
        return list(only) if only else ["*"]
    fixtures = [f for f in (manifest.get("fixtures") or []) if isinstance(f, dict)]
    if only:
        missing: list[str] = []
        for token in only:
            matches = [
                f
                for f in fixtures
                if f.get("id") == token or f.get("expected_kind") == token
            ]
            if not matches:
                missing.append(token)
            else:
                for fixture in matches:
                    if not Path(str(fixture.get("wav_path", ""))).is_file():
                        missing.append(str(fixture.get("id", token)))
        return missing

    missing = [
        str(fixture.get("id", "?"))
        for fixture in fixtures
        if not Path(str(fixture.get("wav_path", ""))).is_file()
    ]
    present_kinds = {
        str(fixture.get("expected_kind"))
        for fixture in fixtures
        if fixture.get("expected_kind")
    }
    if present_kinds:
        for kind in DEFAULT_EXPECTED_KINDS:
            if kind not in present_kinds:
                missing.append(kind)
    return missing


def load_manifest_fixtures(manifest_path: Path) -> dict | None:
    if not manifest_path.exists():
        return None
    try:
        payload = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as err:
        print(f"warning: manifest unreadable ({err}); re-fetching", file=sys.stderr)
        return None
    fixtures = payload.get("fixtures") if isinstance(payload, dict) else payload
    if not isinstance(fixtures, list):
        return None
    return {"fixtures": fixtures}


# --------------------------------------------------------------------------
# Orchestration
# --------------------------------------------------------------------------


def ensure_fixtures(args: argparse.Namespace, manifest: Path) -> None:
    current = load_manifest_fixtures(manifest)
    missing = fixtures_needing_fetch(current, args.only)
    if not missing:
        print(f"fixtures present ({manifest})")
        return
    print(f"fetching missing fixtures: {', '.join(missing)}")
    command = build_fetch_command(
        args.fetcher, manifest.parent, args.duration_secs, args.only
    )
    result = subprocess.run(command, cwd=REPO_ROOT)
    if result.returncode != 0:
        raise OrchestratorError(
            f"fetch failed (exit {result.returncode}); fix the URLs/network or "
            "place the WAVs manually, then re-run with --no-fetch"
        )


def ensure_binary(args: argparse.Namespace) -> Path:
    if args.no_build:
        if not args.bin.is_file():
            raise OrchestratorError(f"--no-build given but {args.bin} does not exist")
        return args.bin
    env = os.environ.copy()
    env["AWS_LC_SYS_USE_SYSTEM"] = "0"
    print("building long_tape_bench (release) …")
    result = subprocess.run(
        ["cargo", "build", "--release", "--bin", "long_tape_bench"],
        cwd=REPO_ROOT,
        env=env,
    )
    if result.returncode != 0 or not args.bin.is_file():
        raise OrchestratorError(
            f"cargo build --release --bin long_tape_bench failed (exit {result.returncode})"
        )
    return args.bin


def run_bench(args: argparse.Namespace, manifest: Path, binary: Path) -> int:
    command = build_binary_command(
        binary,
        manifest,
        args.out,
        args.threads,
        args.only,
        args.skip_llm,
        args.llm_base_url,
        args.llm_model,
        args.whisper_model,
        args.diarization_seg,
        args.diarization_emb,
    )
    print(f"running: {' '.join(command)}")
    result = subprocess.run(command, cwd=REPO_ROOT)
    if result.returncode >= 2:
        raise OrchestratorError(
            f"long_tape_bench failed during setup (exit {result.returncode})"
        )
    return result.returncode


def write_report(args: argparse.Namespace, results_path: Path) -> Path:
    report = load_results(results_path)
    report_path = args.out / REPORT_FILENAME
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(render_report(report), encoding="utf-8")
    return report_path


def run_pipeline(args: argparse.Namespace) -> int:
    manifest = args.manifest
    if not args.no_fetch:
        ensure_fixtures(args, manifest)
    binary = ensure_binary(args)
    bench_exit = run_bench(args, manifest, binary)
    results_path = args.out / RESULTS_FILENAME
    report_path = write_report(args, results_path)
    print(f"report written: {report_path}")
    if bench_exit != 0:
        print("one or more fixtures FAILED — see the report", file=sys.stderr)
        return 1
    return 0


# --------------------------------------------------------------------------
# Offline self-test
# --------------------------------------------------------------------------


def synthetic_report(fail_second: bool = False) -> dict:
    return {
        "schema_version": 1,
        "generated_at": "2026-12-31T00:00:00",
        "host": {"os": "linux", "arch": "x86_64", "threads": 4},
        "engines": {
            "whisper_model": "/models/ggml-small-q5_1.bin",
            "whisper_backend": "server",
            "diarization_seg": "/models/seg.onnx",
            "diarization_emb": "/models/emb.onnx",
            "llm_base_url": "http://127.0.0.1:18080/v1",
            "llm_model": "qwen3.5-2b",
            "skip_llm": False,
        },
        "fixtures": [
            {
                "id": "meeting_ami_es2004a",
                "wav_path": "/fixtures/meeting.wav",
                "expected_kind": "meeting",
                "expected_speakers_min": 3,
                "expected_speakers_max": 4,
                "source_name": "AMI ES2004a",
                "license": "AMI",
                "manifest_duration_s": 1200.0,
                "pass": True,
                "error": None,
                "audio_duration_s": 1200.0,
                "vm_hwm_kb": 512000,
                "decode": {"decode_wall_s": 0.5, "sample_count": 19200000},
                "whisper": {
                    "whisper_wall_s": 60.0,
                    "whisper_rtf": 0.05,
                    "whisper_segment_count": 300,
                    "transcript_word_count": 30000,
                    "transcript_char_count": 150000,
                    "max_timestamp_ms": 1199000,
                },
                "diarization": {
                    "diarization_wall_s": 30.0,
                    "diarization_rtf": 0.025,
                    "raw_turn_count": 400,
                    "detected_speaker_count": 3,
                    "speaker_count_in_expected_range": True,
                    "attributed_segment_count": 310,
                    "unassigned_segment_count": 10,
                    "unassigned_ratio": 0.032,
                    "speaker_talk_time_s": {"Speaker 1": 400.0, "Speaker 2": 380.0},
                    "embedding_dim_ok": True,
                },
                "llm": {
                    "llm_wall_s": 45.0,
                    "got_kind": "meeting",
                    "kind_match": True,
                    "map_chunk_count": 5,
                    "parse_ok": True,
                    "error": None,
                    "title": "Weekly sync",
                    "summary_char_count": 1200,
                    "key_section_heading_present": True,
                    "dup_bullet_count": 0,
                    "tags": ["planning"],
                    "task_count": 2,
                    "tasks": ["Ship the bench", "Write the docs"],
                    "highlight_count": 3,
                },
            },
            {
                "id": "lecture_mit_ocw",
                "wav_path": "/fixtures/lecture.wav",
                "expected_kind": "lecture",
                "expected_speakers_min": 1,
                "expected_speakers_max": 2,
                "source_name": "MIT OCW",
                "license": "MIT",
                "manifest_duration_s": 1200.0,
                "pass": not fail_second,
                "error": "stage 2 (whisper) failed: unreachable" if fail_second else None,
                "audio_duration_s": 1199.0 if not fail_second else None,
                "vm_hwm_kb": 400000,
                "decode": {"decode_wall_s": 0.4, "sample_count": 19184000},
                "whisper": None if fail_second else {
                    "whisper_wall_s": 55.0,
                    "whisper_rtf": 0.046,
                    "whisper_segment_count": 280,
                    "transcript_word_count": 28000,
                    "transcript_char_count": 140000,
                    "max_timestamp_ms": 1198000,
                },
                "diarization": None if fail_second else {
                    "diarization_wall_s": 28.0,
                    "diarization_rtf": 0.023,
                    "raw_turn_count": 120,
                    "detected_speaker_count": 1,
                    "speaker_count_in_expected_range": True,
                    "attributed_segment_count": 285,
                    "unassigned_segment_count": 5,
                    "unassigned_ratio": 0.018,
                    "speaker_talk_time_s": {"Speaker 1": 1100.0},
                    "embedding_dim_ok": True,
                },
                "llm": None,
            },
        ],
        "peak_vm_hwm_kb": 512000,
    }


def self_test() -> int:
    failures: list[str] = []

    def check(condition: bool, message: str) -> None:
        if not condition:
            failures.append(message)

    # 1. Report rendering covers every required section.
    report_md = render_report(synthetic_report(fail_second=True))
    for needle in (
        "# Long-Audio Tape Bench Report",
        "## Scoreboard",
        "| Case | Dur | Whisper RTF | Diar RTF | Speakers (got/exp) |",
        "meeting_ami_es2004a",
        "FAIL",
        "## Failures",
        "stage 2 (whisper) failed",
        "## Per-Speaker Talk Time",
        "Speaker 1",
        "## Peak RSS",
        "MB",
    ):
        check(needle in report_md, f"report missing {needle!r}")

    # 2. Compare rendering diffs both runs.
    compare_md = render_compare(
        synthetic_report(), synthetic_report(), "a.json", "b.json"
    )
    for needle in (
        "# Bench Comparison",
        "| Fixture | Whisper RTF (A → B, Δ)",
        "meeting_ami_es2004a",
        "lecture_mit_ocw",
        "+0.000",
    ):
        check(needle in compare_md, f"compare missing {needle!r}")

    # 3. Command builders forward the documented flags.
    fetch_cmd = build_fetch_command(Path("/f"), Path("/out"), 600, ["meeting_ami_es2004a"])
    check(fetch_cmd[1] == "/f" and "--duration-secs" in fetch_cmd and "600" in fetch_cmd,
          "fetch command malformed")
    check("--categories" in fetch_cmd and "meeting_ami_es2004a" in fetch_cmd,
          "fetch categories missing")
    bin_cmd = build_binary_command(
        Path("/b"), Path("/m"), Path("/o"), 4, ["x"], True,
        "http://llm/v1", "model", "/w.bin", "/s.onnx", "/e.onnx",
    )
    for expected in (
        "--manifest", "/m", "--out", "/o", "--threads", "4",
        "--only", "x", "--skip-llm", "--llm-base-url", "http://llm/v1",
        "--llm-model", "model", "--whisper-model", "/w.bin",
        "--diarization-seg", "/s.onnx", "--diarization-emb", "/e.onnx",
    ):
        check(expected in bin_cmd, f"binary command missing {expected!r}")

    # 4. Fetch-need detection.
    check(fixtures_needing_fetch(None, None) == ["*"], "no manifest must fetch everything")
    check(fixtures_needing_fetch(None, ["a"]) == ["a"], "--only must scope the fetch")
    with tempfile.TemporaryDirectory(prefix="long-tape-selftest-") as tmp:
        tmp_path = Path(tmp)
        wav = tmp_path / "present.wav"
        wav.write_bytes(b"RIFF")
        manifest = {
            "fixtures": [
                {"id": "a", "wav_path": str(wav)},
                {"id": "b", "wav_path": str(tmp_path / "missing.wav")},
            ]
        }
        check(fixtures_needing_fetch(manifest, None) == ["b"], "missing wav detection")
        check(fixtures_needing_fetch(manifest, ["a"]) == [], "present wav detection")
        check(load_manifest_fixtures(tmp_path / "nope.json") is None, "absent manifest")

    if failures:
        for failure in failures:
            print(f"SELF-TEST FAIL: {failure}", file=sys.stderr)
        return 1
    print("SELF-TEST OK: report, compare, command builders, fetch detection")
    return 0


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--duration-secs", type=int, default=1200,
                        help="fixture clip length forwarded to the fetcher (0 = full)")
    parser.add_argument("--only", help="comma-separated fixture ids (default: all)")
    parser.add_argument("--skip-llm", action="store_true", help="skip Stage 4 extraction")
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--llm-base-url", default=None)
    parser.add_argument("--llm-model", default=None)
    parser.add_argument("--whisper-model", default=None)
    parser.add_argument("--diarization-seg", default=None)
    parser.add_argument("--diarization-emb", default=None)
    parser.add_argument("--fetcher", type=Path, default=DEFAULT_FETCHER)
    parser.add_argument("--bin", type=Path, default=DEFAULT_BIN)
    parser.add_argument("--no-fetch", action="store_true",
                        help="skip the fixture fetch step")
    parser.add_argument("--no-build", action="store_true",
                        help="skip cargo build and use the existing binary")
    parser.add_argument("--compare", nargs=2, metavar=("RUN_A", "RUN_B"),
                        help="diff two long_tape_results.json files and exit")
    parser.add_argument("--self-test", action="store_true",
                        help="run the offline self-test and exit")
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if args.compare:
        left_path, right_path = (Path(path) for path in args.compare)
        try:
            left = load_results(left_path)
            right = load_results(right_path)
        except OrchestratorError as err:
            print(f"error: {err}", file=sys.stderr)
            return 2
        print(render_compare(left, right, left_path.name, right_path.name))
        return 0

    args.only = (
        [part.strip() for part in args.only.split(",") if part.strip()]
        if args.only
        else None
    )
    args.out.mkdir(parents=True, exist_ok=True)
    try:
        return run_pipeline(args)
    except OrchestratorError as err:
        print(f"error: {err}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
