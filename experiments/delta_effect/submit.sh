#!/usr/bin/env bash
# Run from this directory: ./submit.sh. Builds pex and submits `pex-deltas.sh
set -euo pipefail

# check if results already exist
if compgen -G "results/delta-*.csv" > /dev/null; then
    echo "results/delta-*.csv already exist. Move or delete before running" >&2
    exit 1
fi

cargo build --release
mkdir -p results/stdout
sbatch pex-deltas.sh
