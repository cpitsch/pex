"""Collect the results of pex-compare.sh into one CSV, with a row for every run, finished or not.

Usage: python3 experiments/related_work/collect_results.py [--runs runs.tsv] [--results results]
       [--job ID] [--out results.csv]
Run i is line i (from 0) of runs.tsv and wrote results/run-<i>.csv if it finished. With --job
(the array job's ID), sacct gives each run's state (COMPLETED, OUT_OF_MEMORY, TIMEOUT, ...), peak
memory and wall time. Runs without a CSV keep their log, notion and type, with empty metrics.
"""

import argparse
import csv
import subprocess
from pathlib import Path


def sacct(job: str) -> dict[int, dict[str, str]]:
    """State, peak memory and wall time per array index"""
    out = subprocess.run(
        ["sacct", "-j", job, "-P", "-n", "--format=JobID,State,MaxRSS,Elapsed"],
        capture_output=True, text=True, check=True,
    ).stdout
    info: dict[int, dict[str, str]] = {}
    for line in out.splitlines():
        job_id, state, max_rss, elapsed = line.split("|")
        base, _, step = job_id.partition(".")
        index = base.partition("_")[2]
        # Pending ranges like 123_[5-15] have no single index
        if not index.isdigit():
            continue
        entry = info.setdefault(int(index), {"state": "", "max_rss": "", "elapsed": ""})
        if not step:
            # "CANCELLED by 123" -> CANCELLED
            entry["state"] = state.split()[0]
            entry["elapsed"] = elapsed
        # The job line has no MaxRSS; the batch step has the program's
        if max_rss:
            entry["max_rss"] = max(entry["max_rss"], max_rss, key=rss_bytes)
    return info


def rss_bytes(rss: str) -> float:
    units = {"K": 2**10, "M": 2**20, "G": 2**30, "T": 2**40}
    if not rss:
        return 0
    if rss[-1] in units:
        return float(rss[:-1]) * units[rss[-1]]
    return float(rss)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--runs", type=Path, default=Path("runs.tsv"))
    parser.add_argument("--results", type=Path, default=Path("results"))
    parser.add_argument("--job", help="ID of the array job, for the states from sacct")
    parser.add_argument("--out", type=Path, default=Path("results.csv"))
    args = parser.parse_args()

    runs = [line.split("\t") for line in args.runs.read_text().splitlines() if line]
    states = sacct(args.job) if args.job else {}

    header = None
    rows = []
    for i, (log, notion, ob_type) in enumerate(runs):
        result = args.results / f"run-{i}.csv"
        row = None
        if result.exists():
            with result.open(newline="") as f:
                reader = csv.DictReader(f)
                header = header or reader.fieldnames
                row = next(reader, None)
        info = states.get(i, {})
        status = "ok" if row else info.get("state") or "missing"
        # The best notions report their chosen type; the others the one they ran on
        row = row or {"log": log, "notion": notion, "type": ob_type}
        rows.append({"run": i, "status": status, **row,
                     "max_rss": info.get("max_rss", ""), "elapsed": info.get("elapsed", "")})

    if header is None:
        header = ["log", "notion", "type"]
    fields = ["run", "status", *header, "max_rss", "elapsed"]
    with args.out.open("w", newline="") as f:
        writer = csv.DictWriter(f, fields, restval="")
        writer.writeheader()
        writer.writerows(rows)

    for r in rows:
        total = f"{float(r['total']):.3f}" if r.get("total") else "-"
        print(f"{r['run']:>4}  {r['status']:<14} {Path(r['log']).name:<36} {r['notion']:<16} "
              f"{r['type'] or '-':<14} total {total:<6} {r['max_rss'] or ''}")
    n_ok = sum(r["status"] == "ok" for r in rows)
    print(f"\n{n_ok} of {len(rows)} runs finished; wrote {args.out}")


if __name__ == "__main__":
    main()
