#!/usr/bin/env bash
# Run from this directory: ./submit.sh. Builds the example, installs the dependencies
# of courier_t_test.py and submits courier-t-test.sh
set -euo pipefail

cargo build --release --example type_1_error_rate_prep
# Installs courier_t_test.py's Python and dependencies here, in case compute nodes have no
# internet
uv sync --script courier_t_test.py
# Slurm does not create the --output directory
mkdir -p results
sbatch courier-t-test.sh
