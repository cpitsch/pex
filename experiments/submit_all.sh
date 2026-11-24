set -euo pipefail

for experiment in related_work delta_effect type_1_error; do
    echo "=== $experiment"
    (cd "$experiment" && bash submit.sh)
done
