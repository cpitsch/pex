#!/usr/bin/zsh

### Job Parameters
#SBATCH --job-name=pex-type-1-error
#SBATCH --time=0:20:00
#SBATCH --cpus-per-task=1
#SBATCH --mem=4G
#SBATCH --partition=c23ms
#SBATCH --output=results/courier_t_test.txt

### Program Code
PREP_EXE="../../target/release/examples/type_1_error_rate_prep"
REPETITIONS=10000
# Only update the TQDM progress bar every minute
export TQDM_MININTERVAL=60

"$PREP_EXE" ../../logs/order_management.xml.gz om_units.csv
uv run courier_t_test.py "$REPETITIONS"
