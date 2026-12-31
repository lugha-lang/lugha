#!/usr/bin/env python3
"""lughac's two routes side by side over the program suite: each program
in tests/programs/ that runs is built from the syntax tree (--via=ast) and
from the MIR (--via=mir) at -O0 and -O2, timed; the -O2 builds' sizes are
compared, and each runs once through bench/measure.c for its peak memory.

    python3 bench/measure/routes.py [--lughac PATH] [--only TEXT] [--csv FILE]

It prints the total build time per route and level, and every program
whose MIR build is more than 10% larger or uses more than 10% more peak
memory than its old build (and at least 64 KB more, below which the
numbers are noise). A program both routes refuse (a `debug` call at -O2)
is left out of that level; it exits 1 when only one route builds it.
"""

import argparse
import csv
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROGRAMS = ROOT / "tests" / "programs"
MEASURE_SRC = ROOT / "bench" / "measure.c"
ROUTES = ("ast", "mir")
LEVELS = ("-O0", "-O2")
# Gates: more than this much larger, and at least NOISE_KB more.
RATIO = 1.10
NOISE_KB = 64


def cases(only):
    """Every program the suite runs: `<name>.la` or `<name>/main.la` with
    a `.stdout` or `.exit` beside it, skipping rejected programs."""
    found = []
    for la in sorted(PROGRAMS.rglob("*.la")):
        if la.name == "main.la" and la.parent != PROGRAMS:
            base = la.parent
        elif (la.parent / "main.la").exists():
            continue  # a module of a directory case
        else:
            base = la.with_suffix("")
        stdout, exit_file = Path(f"{base}.stdout"), Path(f"{base}.exit")
        if not (stdout.exists() or exit_file.exists()):
            continue
        rel = str(base.relative_to(PROGRAMS))
        if only and only not in rel:
            continue
        found.append((rel, la, base))
    return found


def extras(base):
    """The arguments, stdin, environment and scratch request beside a case."""
    args_file, stdin_file = Path(f"{base}.args"), Path(f"{base}.stdin")
    env_file, scratch = Path(f"{base}.envvars"), Path(f"{base}.scratch")
    args = args_file.read_text().splitlines() if args_file.exists() else []
    stdin = stdin_file.read_bytes() if stdin_file.exists() else b""
    env = {}
    if env_file.exists():
        for line in env_file.read_text().splitlines():
            if "=" in line:
                key, value = line.split("=", 1)
                env[key] = value
    return args, stdin, env, scratch.exists()


def build(lughac, route, level, source, out):
    """Builds `source` into `out`; (seconds, ok, stderr)."""
    started = time.monotonic()
    result = subprocess.run(
        [lughac, "build", f"--via={route}", level, str(source), "-o", str(out)],
        cwd=ROOT, capture_output=True, timeout=600,
    )
    return time.monotonic() - started, result.returncode == 0, result.stderr.decode(errors="replace")


def peak_kb(measure, exe, base, work):
    """Runs `exe` once as the suite does (one worker): its peak RSS in KB,
    or None when it couldn't be measured."""
    args, stdin, env, scratch = extras(base)
    result_file = work / "measure.txt"
    cwd = Path(tempfile.mkdtemp(dir=work)) if scratch else ROOT
    environment = {**os.environ, "LUGHA_WORKERS": "1", **env}
    try:
        subprocess.run(
            [str(measure), str(result_file), str(exe), *args],
            input=stdin, cwd=cwd, env=environment, capture_output=True, timeout=120,
        )
        _, kb = result_file.read_text().split()
        return int(kb)
    except (subprocess.TimeoutExpired, OSError, ValueError):
        return None


def over(mir, ast):
    """Whether the MIR's figure misses the gate against the old one's."""
    return mir is not None and ast is not None and mir > ast * RATIO and mir - ast >= NOISE_KB


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--lughac", default=str(ROOT / "target" / "release" / "lughac"))
    parser.add_argument("--only", help="only cases whose path contains TEXT")
    parser.add_argument("--csv", help="also write every figure to FILE")
    opts = parser.parse_args()
    work = Path(tempfile.mkdtemp(prefix="lugha-routes-"))
    measure = work / "measure"
    subprocess.run(["gcc", "-O2", "-o", str(measure), str(MEASURE_SRC)], check=True)
    rows, failed = [], []
    totals = {(r, lv): 0.0 for r in ROUTES for lv in LEVELS}
    try:
        for rel, source, base in cases(opts.only):
            row = {"case": rel}
            for level in LEVELS:
                built = {}
                for route in ROUTES:
                    out = work / f"p-{route}{level}"
                    seconds, ok, err = build(opts.lughac, route, level, source, out)
                    built[route] = (seconds, ok, err, out)
                # Refused by both, as a `debug` call is at -O2: not compared.
                if not any(ok for _, ok, _, _ in built.values()):
                    continue
                for route, (seconds, ok, err, out) in built.items():
                    totals[(route, level)] += seconds
                    row[f"build_{route}{level}"] = round(seconds, 3)
                    if not ok:
                        failed.append(f"{rel} --via={route} {level}: {err.strip()[:200]}")
                        continue
                    if level == "-O2":
                        row[f"size_{route}"] = out.stat().st_size // 1024
                        row[f"peak_{route}"] = peak_kb(measure, out, base, work)
            rows.append(row)
            print(f"{rel}: built", file=sys.stderr)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    if opts.csv:
        with open(opts.csv, "w", newline="") as f:
            fields = sorted({k for row in rows for k in row}, key=lambda k: (k != "case", k))
            writer = csv.DictWriter(f, fieldnames=fields)
            writer.writeheader()
            writer.writerows(rows)
    print(f"{len(rows)} programs")
    for level in LEVELS:
        ast, mir = totals[("ast", level)], totals[("mir", level)]
        change = (mir / ast - 1) * 100 if ast else 0.0
        print(f"build {level}: ast {ast:.1f} s, mir {mir:.1f} s ({change:+.1f}%)")
    for kind, label in (("size", "binary size (KB)"), ("peak", "peak memory (KB)")):
        misses = [
            (r["case"], r.get(f"{kind}_ast"), r.get(f"{kind}_mir"))
            for r in rows
            if over(r.get(f"{kind}_mir"), r.get(f"{kind}_ast"))
        ]
        print(f"{label}: {len(misses)} over the gate")
        for case, ast, mir in misses:
            print(f"  {case}: ast {ast}, mir {mir} ({(mir / ast - 1) * 100:+.0f}%)")
    for line in failed:
        print(f"FAILED {line}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
