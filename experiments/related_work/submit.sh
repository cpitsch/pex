#!/usr/bin/env bash
# Run from this directory: ./submit.sh. Builds pex, creates runs.tsv and submits
# pex-compare.sh
set -euo pipefail

if compgen -G "results/run-*.csv" > /dev/null; then
    echo "results/run-*.csv already exist. Move or delete before running" >&2
    exit 1
fi

cargo build --release
../../target/release/pex ../../logs compare --list-runs \
    --only cc --only leading-best --only divergence-best --only stat > runs.tsv

# Get the number of runs (number of jobs in the array job)
n=$(wc -l < runs.tsv)
if (( n == 0 )); then
    echo "no runs for ../../logs" >&2
    exit 1
fi
echo "$n runs"

mkdir -p results/stdout
sbatch --array=0-$(( n - 1 )) pex-compare.sh
