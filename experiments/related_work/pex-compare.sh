#!/usr/bin/zsh

### Job Parameters
#SBATCH --job-name=pex-compare
#SBATCH --time=4:00:00
#SBATCH --cpus-per-task=32
#SBATCH --mem=64G
#SBATCH --partition=c23ms
#SBATCH --array=0-0
#SBATCH --output=results/stdout/pex-compare-%a.txt

# One task per line of runs.tsv (log, notion, type), which compare --list-runs writes. The
# --array above is a placeholder; submit with submit.sh next to this script, which builds,
# writes runs.tsv and sets the range from the number of runs.
# Runs that exceed --mem are killed and leave no CSV; sacct shows them as OUT_OF_MEMORY.
# compare-one appends to its CSV: delete results/run-<i>.csv before rerunning task i.

### Program Code
# Slurm starts the job in the directory of sbatch: this one, with submit.sh
RUNS="runs.tsv"
OUT_DIR="results"
PEX_EXE="../../target/release/pex"
# Options for stat. Empty: the paper's method (delta 0.2) is the default; for ablations, e.g.
# (--delta 0.3 --no-single-component-rows --no-drop-redundant)
STAT_OPTS=()

IFS=$'\t' read -r log notion ob_type <<< "$(sed -n "$((SLURM_ARRAY_TASK_ID + 1))p" "$RUNS")"
out_file="$OUT_DIR/run-${SLURM_ARRAY_TASK_ID}.csv"

"$PEX_EXE" "$log" compare-one "$notion" ${ob_type:+"$ob_type"} "${STAT_OPTS[@]}" \
    --csv "$out_file"
