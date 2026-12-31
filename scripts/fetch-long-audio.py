#!/usr/bin/env python3
"""Long-audio Tape bench fixture fetcher (stdlib-only Python 3 + ffmpeg CLI).

Downloads the long-audio bench categories into 16 kHz mono 16-bit PCM WAV
files plus a ``manifest.json`` the bench binary consumes. The four default
categories always ship; ``meeting_ami_es2004c`` is an opt-in category fetched
only when named explicitly via ``--categories`` (it backs the saved-speaker
resurfacing bench as the ES2004c probe recording). Every download streams to
a ``.part`` file with HTTP Range resume and 3 attempts per URL, then falls
through the category's fallback URLs before giving up.

The URLs below are best-known public mirrors for each source; re-check them
before a live bench run (the fetcher fails honestly and lists every URL it
attempted). ``--self-test`` validates the category table, the WAV header /
duration checker and the manifest schema fully offline.

Usage:
    python3 scripts/fetch-long-audio.py --self-test
    python3 scripts/fetch-long-audio.py --dry-run
    python3 scripts/fetch-long-audio.py --categories meeting_ami_es2004a
    python3 scripts/fetch-long-audio.py --categories meeting_ami_es2004c
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import wave
import zipfile
from dataclasses import dataclass
from pathlib import Path

DEFAULT_OUT = Path("bench_fixtures/long_audio")
USER_AGENT = (
    "EssenciaLongTapeBench/1.0 (+https://github.com/essencia-desktop/essencia) "
    "stdlib-fetcher"
)
MAX_ATTEMPTS_PER_URL = 3
CHUNK_BYTES = 1024 * 256
# Bench target: fixtures are ~20 minutes. A trimmed fixture must be at least
# min(duration_secs, 1140) s; an unclipped (duration_secs == 0) fixture must
# be at least 1200 s. The small epsilon absorbs PCM rounding.
DURATION_EPSILON_S = 0.05
VALID_KINDS = ("meeting", "lecture", "interview", "general")


@dataclass(frozen=True)
class Category:
    """One long-audio bench fixture definition."""

    id: str
    expected_kind: str
    expected_speakers_min: int
    expected_speakers_max: int
    source_name: str
    license: str
    urls: tuple[str, ...]  # primary first, then fallbacks
    # Opt-in categories stay out of the default fetch set (no --categories);
    # they are fetched only when named explicitly.
    opt_in: bool = False


CATEGORIES: dict[str, Category] = {
    cat.id: cat
    for cat in (
        Category(
            id="meeting_ami_es2004a",
            expected_kind="meeting",
            expected_speakers_min=2,
            expected_speakers_max=6,
            source_name="AMI Meeting Corpus ES2004b/c (4-speaker headset mixdown, ~39 min)",
            license="CC BY 4.0",
            urls=(
                "https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/ES2004b/audio/ES2004b.Mix-Headset.wav",
                "https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/ES2004c/audio/ES2004c.Mix-Headset.wav",
            ),
        ),
        Category(
            id="lecture_mit_ocw",
            expected_kind="lecture",
            expected_speakers_min=1,
            expected_speakers_max=2,
            source_name="MIT OpenCourseWare 6.006 Introduction to Algorithms Lecture 1",
            license="CC BY-NC-SA 4.0",
            urls=(
                "https://archive.org/download/MIT6.006F11/MIT6_006F11_lec01_300k.mp4",
                "https://archive.org/download/MIT6.006F11/MIT6_006F11_lec02_300k.mp4",
            ),
        ),
        Category(
            id="interview_coraal",
            expected_kind="interview",
            expected_speakers_min=2,
            expected_speakers_max=3,
            source_name="Oakland Neighborhood History Project: Donald Mockel Interview (archive.org)",
            license="CC BY-NC-SA 4.0 / Public Oral History Archive",
            urls=(
                "https://archive.org/download/copl_000091/copl_000091_a_access.mp3",
                "https://archive.org/download/csmha_000282/csmha_000282_t01_access.mp3",
            ),
        ),
        Category(
            id="general_librivox",
            expected_kind="general",
            expected_speakers_min=1,
            expected_speakers_max=1,
            source_name="LibriVox public-domain audiobook (Three Hundred Aesop's Fables, English)",
            license="Public Domain",
            urls=(
                "https://archive.org/download/threehundredaesopsfables_2611_librivox/threehundredaesopsfables_000_aesop_128kb.mp3",
                "https://archive.org/download/threehundredaesopsfables_2611_librivox/threehundredaesopsfables_001_aesop_128kb.mp3",
            ),
        ),
        # Opt-in: the ES2004c probe recording for the saved-speaker resurfacing
        # bench (enroll from ES2004b audio, probe this distinct same-team meeting).
        # Fallback is ES2004d (another distinct session of the same 4 speakers),
        # never ES2004b, so the positive probe cannot degenerate into enroll audio.
        Category(
            id="meeting_ami_es2004c",
            expected_kind="meeting",
            expected_speakers_min=2,
            expected_speakers_max=6,
            source_name="AMI Meeting Corpus ES2004c (4-speaker headset mixdown, ~39 min; ES2004d fallback)",
            license="CC BY 4.0",
            urls=(
                "https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/ES2004c/audio/ES2004c.Mix-Headset.wav",
                "https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/ES2004d/audio/ES2004d.Mix-Headset.wav",
            ),
            opt_in=True,
        ),
    )
}


class FetchError(RuntimeError):
    """A fixture could not be fetched, transcoded, or verified."""


# --------------------------------------------------------------------------
# WAV verification
# --------------------------------------------------------------------------


def check_wav_header(path: Path) -> tuple[int, int, int, int]:
    """Return ``(rate_hz, channels, sample_width_bytes, frames)`` or raise."""
    with wave.open(str(path), "rb") as wav:
        return (
            wav.getframerate(),
            wav.getnchannels(),
            wav.getsampwidth(),
            wav.getnframes(),
        )


def duration_ok(actual_s: float, requested_s: int) -> bool:
    """True when a fetched fixture is long enough for the bench target.

    ``requested_s == 0`` means the full, unclipped recording: it must be at
    least 1200 s. Otherwise the fixture must reach ``min(requested_s, 1140)``
    seconds (the 1140 s floor absorbs small source-length shortfalls on the
    20-minute target).
    """
    min_required = 1200 if requested_s <= 0 else min(requested_s, 1140)
    return actual_s + DURATION_EPSILON_S >= min_required


def verify_wav(path: Path, requested_s: int) -> tuple[float, str | None]:
    """Validate the transcoded WAV; return ``(duration_s, error_or_none)``."""
    try:
        rate, channels, width, frames = check_wav_header(path)
    except (wave.Error, OSError) as err:
        return 0.0, f"{path}: unreadable WAV header ({err})"
    if rate != 16000:
        return 0.0, f"{path}: sample rate {rate} Hz, expected 16000 Hz"
    if channels != 1:
        return 0.0, f"{path}: {channels} channels, expected mono (1)"
    if width != 2:
        return 0.0, f"{path}: {width * 8}-bit PCM, expected 16-bit"
    duration_s = frames / rate if rate else 0.0
    if not duration_ok(duration_s, requested_s):
        target = 1200 if requested_s <= 0 else min(requested_s, 1140)
        return duration_s, (
            f"{path}: duration {duration_s:.1f}s is below the {target}s bench minimum"
        )
    return duration_s, None


# --------------------------------------------------------------------------
# Download
# --------------------------------------------------------------------------


def _progress(streamed: int, total: int | None) -> None:
    if not sys.stderr.isatty():
        return
    if total and total > 0:
        pct = 100.0 * streamed / total
        sys.stderr.write(
            f"\r  {pct:5.1f}%  {streamed / 1e6:8.1f} MB / {total / 1e6:.1f} MB"
        )
    else:
        sys.stderr.write(f"\r  {streamed / 1e6:8.1f} MB")
    sys.stderr.flush()


def download_to(url: str, part_path: Path) -> Path:
    """Stream ``url`` into ``part_path`` with Range resume; return final path.

    Three attempts per URL. A partial ``.part`` survives between attempts so
    a Range-capable server resumes the download instead of restarting it.
    """
    last_err: str | None = None
    for attempt in range(1, MAX_ATTEMPTS_PER_URL + 1):
        resume_from = part_path.stat().st_size if part_path.exists() else 0
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        if resume_from > 0:
            request.add_header("Range", f"bytes={resume_from}-")
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                status = getattr(response, "status", response.getcode())
                if resume_from > 0 and status != 206:
                    # Server ignored the Range header: restart from scratch.
                    resume_from = 0
                total = response.headers.get("Content-Length")
                total = int(total) + resume_from if total else None
                mode = "ab" if resume_from > 0 and status == 206 else "wb"
                if mode == "wb":
                    resume_from = 0
                streamed = resume_from
                with open(part_path, mode) as out:
                    while True:
                        chunk = response.read(CHUNK_BYTES)
                        if not chunk:
                            break
                        out.write(chunk)
                        streamed += len(chunk)
                        _progress(streamed, total)
            sys.stderr.write("\n")
            return part_path
        except (urllib.error.URLError, OSError, ValueError) as err:
            last_err = str(err)
            sys.stderr.write(f"\n  attempt {attempt}/{MAX_ATTEMPTS_PER_URL} failed: {err}\n")
            time.sleep(1.0 * attempt)
    raise FetchError(f"{url}: download failed after {MAX_ATTEMPTS_PER_URL} attempts ({last_err})")


def fetch_category(
    category: Category,
    out_dir: Path,
    duration_secs: int,
    force: bool,
    ffmpeg: str,
) -> dict:
    """Download + transcode + verify one category; return its manifest entry."""
    raw_dir = out_dir / "raw"
    raw_dir.mkdir(parents=True, exist_ok=True)
    target = out_dir / f"{category.id}.wav"
    if target.exists() and not force:
        duration_s, error = verify_wav(target, duration_secs)
        if error is None:
            print(f"[{category.id}] reusing existing {target}")
            return manifest_entry(category, target, duration_s)
        print(f"[{category.id}] existing WAV invalid ({error}); re-fetching")

    last_err: str | None = None
    for index, url in enumerate(category.urls):
        label = "primary" if index == 0 else f"fallback {index}"
        suffix = Path(url.split("?")[0]).suffix or ".bin"
        part_path = raw_dir / f"{category.id}{suffix}.part"
        print(f"[{category.id}] trying {label} URL: {url}")
        try:
            part_path = download_to(url, part_path)
            audio_source = prepare_audio_source(part_path, category.id, raw_dir)
            transcode(ffmpeg, audio_source, target, duration_secs)
            part_path.unlink(missing_ok=True)
            duration_s, error = verify_wav(target, duration_secs)
            if error is not None:
                raise FetchError(error)
            print(f"[{category.id}] ready: {target} ({duration_s:.1f}s)")
            return manifest_entry(category, target, duration_s)
        except (FetchError, subprocess.SubprocessError) as err:
            last_err = str(err)
            print(f"[{category.id}] {label} URL failed: {last_err}")
    attempted = ", ".join(category.urls)
    raise FetchError(
        f"{category.id}: every URL failed (last: {last_err}); attempted: {attempted}"
    )


def prepare_audio_source(part_path: Path, category_id: str, raw_dir: Path) -> Path:
    """Return an ffmpeg-readable file; extract the first audio member if ZIP."""
    with open(part_path, "rb") as handle:
        magic = handle.read(4)
    if magic != b"PK\x03\x04":
        return part_path
    try:
        with zipfile.ZipFile(part_path) as archive:
            members = [
                name
                for name in archive.namelist()
                if name.lower().endswith((".mp3", ".ogg", ".wav", ".m4a", ".flac"))
                and not name.endswith("/")
            ]
            if not members:
                raise FetchError(f"{category_id}: ZIP archive holds no audio member")
            member = sorted(members)[0]
            extracted = raw_dir / f"{category_id}-extracted{Path(member).suffix}"
            with archive.open(member) as src, open(extracted, "wb") as dst:
                shutil.copyfileobj(src, dst, CHUNK_BYTES)
            print(f"[{category_id}] extracted {member} from ZIP archive")
            return extracted
    except zipfile.BadZipFile as err:
        raise FetchError(f"{category_id}: download looks like a ZIP but is corrupt ({err})") from err


def transcode(ffmpeg: str, source: Path, target: Path, duration_secs: int) -> None:
    """Transcode to 16 kHz mono 16-bit PCM WAV (optionally time-clipped)."""
    command = [ffmpeg, "-y", "-i", str(source)]
    if duration_secs > 0:
        command += ["-t", str(duration_secs)]
    command += ["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", str(target)]
    print(f"[transcode] {' '.join(command)}")
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        tail = (result.stderr or result.stdout or "").strip().splitlines()[-3:]
        raise subprocess.SubprocessError(
            f"ffmpeg exited {result.returncode}: {' | '.join(tail)}"
        )


def manifest_entry(category: Category, wav_path: Path, duration_s: float) -> dict:
    """One ``manifest.json`` record (schema consumed by long_tape_bench)."""
    return {
        "id": category.id,
        "expected_kind": category.expected_kind,
        "wav_path": str(wav_path.resolve()),
        "duration_s": round(duration_s, 3),
        "expected_speakers_min": category.expected_speakers_min,
        "expected_speakers_max": category.expected_speakers_max,
        "source_name": category.source_name,
        "license": category.license,
    }


def load_manifest(manifest_path: Path) -> dict[str, dict]:
    """Existing manifest entries keyed by fixture id (empty when absent)."""
    if not manifest_path.exists():
        return {}
    try:
        payload = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError) as err:
        print(f"warning: existing manifest unreadable ({err}); rebuilding")
        return {}
    fixtures = payload.get("fixtures") if isinstance(payload, dict) else payload
    if not isinstance(fixtures, list):
        return {}
    return {
        entry["id"]: entry
        for entry in fixtures
        if isinstance(entry, dict) and isinstance(entry.get("id"), str)
    }


def write_manifest(manifest_path: Path, entries: dict[str, dict]) -> None:
    ordered = [entries[cid] for cid in CATEGORIES if cid in entries]
    ordered += [entry for cid, entry in entries.items() if cid not in CATEGORIES]
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    payload = {
        "schema_version": 1,
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "fixtures": ordered,
    }
    manifest_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


# --------------------------------------------------------------------------
# Commands
# --------------------------------------------------------------------------


def resolve_categories(names: list[str] | None) -> list[Category]:
    if not names:
        # Default fetch set: the four default categories only; opt-in fixtures
        # (meeting_ami_es2004c) are fetched only when named explicitly.
        return [category for category in CATEGORIES.values() if not category.opt_in]
    selected: list[Category] = []
    for name in names:
        category = CATEGORIES.get(name)
        if category is None:
            valid = ", ".join(CATEGORIES)
            raise FetchError(f"unknown category '{name}' (valid: {valid})")
        selected.append(category)
    return selected


def run_fetch(args: argparse.Namespace) -> int:
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        print("error: ffmpeg not found on PATH — install it before fetching", file=sys.stderr)
        return 1
    try:
        categories = resolve_categories(args.categories)
    except FetchError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1

    out_dir = Path(args.out)
    manifest_path = out_dir / "manifest.json"
    entries = load_manifest(manifest_path)

    if args.dry_run:
        print(f"dry run — target dir: {out_dir.resolve()}")
        for category in categories:
            target = out_dir / f"{category.id}.wav"
            state = "present" if target.exists() else "missing"
            print(f"  {category.id} [{state}] kind={category.expected_kind} urls:")
            for index, url in enumerate(category.urls):
                label = "primary" if index == 0 else f"fallback{index}"
                print(f"    {label}: {url}")
            if args.force or state == "missing":
                print(f"    would transcode to {target} (-t {args.duration_secs or 'full'})")
        return 0

    failures = 0
    for category in categories:
        try:
            entries[category.id] = fetch_category(
                category, out_dir, args.duration_secs, args.force, ffmpeg
            )
        except FetchError as err:
            failures += 1
            print(f"error: {err}", file=sys.stderr)
    write_manifest(manifest_path, entries)
    print(f"manifest written: {manifest_path.resolve()}")
    if failures:
        print(f"{failures} category/categories failed", file=sys.stderr)
        return 1
    return 0


def write_synth_wav(path: Path, rate: int, channels: int, width: int, seconds: float) -> None:
    frames = max(1, int(rate * seconds))
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(channels)
        wav.setsampwidth(width)
        wav.setframerate(rate)
        wav.writeframes(b"\x00\x00" * frames * channels)


def self_test() -> int:
    """Offline validation: category table, WAV checker, manifest schema."""
    failures: list[str] = []

    def check(condition: bool, message: str) -> None:
        if not condition:
            failures.append(message)

    # 1. Category table.
    default_ids = {"meeting_ami_es2004a", "lecture_mit_ocw", "interview_coraal", "general_librivox"}
    expected_ids = default_ids | {"meeting_ami_es2004c"}
    check(set(CATEGORIES) == expected_ids, f"category ids changed: {sorted(CATEGORIES)}")
    default_fetched = {cid for cid, category in CATEGORIES.items() if not category.opt_in}
    check(default_fetched == default_ids, f"default fetch set changed: {sorted(default_fetched)}")
    for category in CATEGORIES.values():
        check(len(category.urls) >= 2, f"{category.id}: needs primary + fallback URLs")
        for url in category.urls:
            check(url.startswith("http://") or url.startswith("https://"), f"{category.id}: bad URL {url}")
        check(len(set(category.urls)) == len(category.urls), f"{category.id}: duplicate URLs")
        check(category.expected_kind in VALID_KINDS, f"{category.id}: bad expected_kind")
        check(
            1 <= category.expected_speakers_min <= category.expected_speakers_max <= 8,
            f"{category.id}: bad speaker range",
        )
        check(bool(category.source_name) and bool(category.license), f"{category.id}: missing source/license")
    # Opt-in resurfacing probe contract (ES2004c headset mixdown, 2-6 speakers).
    es2004c = CATEGORIES.get("meeting_ami_es2004c")
    if es2004c is not None:
        check(es2004c.opt_in, "meeting_ami_es2004c must stay opt-in (default set unchanged)")
        check(es2004c.expected_kind == "meeting", "meeting_ami_es2004c: expected_kind must be meeting")
        check(
            (es2004c.expected_speakers_min, es2004c.expected_speakers_max) == (2, 6),
            "meeting_ami_es2004c: speaker range must be 2-6",
        )
        check(
            es2004c.urls[0].endswith("/ES2004c/audio/ES2004c.Mix-Headset.wav"),
            f"meeting_ami_es2004c: primary URL must be ES2004c.Mix-Headset.wav (got {es2004c.urls[0]})",
        )
    # resolve_categories behaviour: default fetch excludes opt-ins; explicit
    # --categories names still resolve opt-in fixtures.
    try:
        default_resolution = [category.id for category in resolve_categories(None)]
        check(
            set(default_resolution) == default_ids,
            f"default --categories resolution changed: {default_resolution}",
        )
        explicit = [category.id for category in resolve_categories(["meeting_ami_es2004c"])]
        check(explicit == ["meeting_ami_es2004c"], "explicit opt-in category must resolve")
    except FetchError as err:
        failures.append(f"resolve_categories failed: {err}")

    # 2. WAV header + duration checker on synthetic files.
    with tempfile.TemporaryDirectory(prefix="long-audio-selftest-") as tmp:
        good = Path(tmp) / "good.wav"
        write_synth_wav(good, 16000, 1, 2, 0.5)
        try:
            rate, channels, width, frames = check_wav_header(good)
            check((rate, channels, width) == (16000, 1, 2), "synthetic WAV header mismatch")
            check(frames == 8000, "synthetic WAV frame count mismatch")
        except (wave.Error, OSError) as err:
            failures.append(f"synthetic WAV unreadable: {err}")

        wrong_rate = Path(tmp) / "wrong-rate.wav"
        write_synth_wav(wrong_rate, 8000, 1, 2, 0.5)
        _, error = verify_wav(wrong_rate, 0)
        check(error is not None and "16000" in error, "wrong-rate WAV must fail verification")

        check(duration_ok(1200.0, 1200), "1200s fixture must satisfy a 1200s request")
        check(duration_ok(1140.0, 1200), "1140s fixture must satisfy the 1140s floor")
        check(not duration_ok(1139.0, 1200), "1139s fixture must fail a 1200s request")
        check(duration_ok(1300.0, 0), "unclipped request accepts >= 1200s")
        check(not duration_ok(1199.0, 0), "unclipped request rejects < 1200s")
        check(duration_ok(300.0, 300), "300s request accepts 300s")
        check(not duration_ok(299.0, 300), "300s request rejects 299s")

        # 3. Manifest schema.
        entry = manifest_entry(CATEGORIES["meeting_ami_es2004a"], good, 1199.987)
        required = {
            "id": str,
            "expected_kind": str,
            "wav_path": str,
            "duration_s": float,
            "expected_speakers_min": int,
            "expected_speakers_max": int,
            "source_name": str,
            "license": str,
        }
        check(set(entry) == set(required), f"manifest entry keys changed: {sorted(entry)}")
        for key, kind in required.items():
            check(isinstance(entry[key], kind), f"manifest '{key}' has the wrong type")

    # 4. ffmpeg presence is informational for the self-test.
    ffmpeg = shutil.which("ffmpeg")
    print(f"ffmpeg: {ffmpeg or 'NOT FOUND (transcoding would fail; self-test still valid)'}")

    if failures:
        for failure in failures:
            print(f"SELF-TEST FAIL: {failure}", file=sys.stderr)
        return 1
    print("SELF-TEST OK: categories, WAV checker, duration rules, manifest schema")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=str(DEFAULT_OUT), help="fixture output directory (default: %(default)s)")
    parser.add_argument(
        "--duration-secs",
        type=int,
        default=1200,
        help="clip each fixture to N seconds (0 = full unclipped recording; default: %(default)s)",
    )
    parser.add_argument(
        "--categories",
        nargs="+",
        help="category ids to fetch (default: the four default categories; meeting_ami_es2004c is opt-in)",
    )
    parser.add_argument("--force", action="store_true", help="re-download even when the target WAV exists")
    parser.add_argument("--dry-run", action="store_true", help="print the plan without touching the network")
    parser.add_argument("--self-test", action="store_true", help="run the offline self-test and exit")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.self_test:
        return self_test()
    if args.duration_secs < 0:
        print("error: --duration-secs must be >= 0 (0 = full length)", file=sys.stderr)
        return 2
    return run_fetch(args)


if __name__ == "__main__":
    sys.exit(main())
