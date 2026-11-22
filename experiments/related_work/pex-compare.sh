#!/usr/bin/zsh

### Job Parameters
#SBATCH --job-name=pex-compare
#SBATCH --time=4:00:00
#SBATCH --cpus-per-task=32
#SBATCH --mem=64G
#SBATCH --partition=c23ms
#SBATCH --array=0-0
#SBATCH --output=stdout/pex-compare-%a.txt

# One task per line of runs.tsv (log, notion, type), which compare --list-runs writes. The
# --array above is a placeholder; submit with the range taken from the number of runs:
#   pex logs compare --list-runs --only cc --only leading-best --only divergence-best --only stat > runs.tsv
#   mkdir -p stdout   # Slurm does not create the --output directory
#   sbatch --array=0-$(( $(wc -l < runs.tsv) - 1 )) experiments/related_work/pex-compare.sh
# Runs that exceed --mem are killed and leave no CSV; sacct shows them as OUT_OF_MEMORY.
# compare-one appends to its CSV: delete results/run-<i>.csv before rerunning task i.

### Program Code
cd ~/pex

RUNS="runs.tsv"
OUT_DIR="results"
PEX_EXE="$HOME/pex/target/release/pex"
# Options for stat, e.g. (--delta 0.2 --drop-implied)
STAT_OPTS=(--delta 0.2 --single-unit-rows --drop-implied)

mkdir -p "$OUT_DIR" stdout

IFS=$'\t' read -r log notion ob_type <<< "$(sed -n "$((SLURM_ARRAY_TASK_ID + 1))p" "$RUNS")"
out_file="$OUT_DIR/run-${SLURM_ARRAY_TASK_ID}.csv"

"$PEX_EXE" "$log" compare-one "$notion" ${ob_type:+"$ob_type"} "${STAT_OPTS[@]}" \
    --csv "$out_file"
