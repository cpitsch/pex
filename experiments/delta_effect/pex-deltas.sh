#!/usr/bin/zsh

### Job Parameters
#SBATCH --job-name=pex-deltas
#SBATCH --time=4:00:00
#SBATCH --cpus-per-task=32
#SBATCH --mem=16G
#SBATCH --partition=c23ms
#SBATCH --output=results/stdout/pex-deltas.txt

### Program Code
OUT_DIR="results"
LOGS="../../logs"
PEX_EXE="../../target/release/pex"
DELTAS=(0.05 0.1 0.15 0.2 0.25 0.3 0.4 0.5 0.6 0.7 0.8 0.9 1.0)
# Options passed to the method, excluding `--delta`. Empty: the paper's method is the default;
# for ablations, e.g. (--no-single-component-rows --no-drop-redundant)
STAT_OPTS=()

for delta in "${DELTAS[@]}"; do
    echo "=== delta $delta"
    "$PEX_EXE" "$LOGS" compare --only stat --delta "$delta" "${STAT_OPTS[@]}" \
        --csv "$OUT_DIR/delta-$delta.csv"
done

# Writes $OUT_DIR/deltas.pdf
uv run plot.py "$OUT_DIR"
