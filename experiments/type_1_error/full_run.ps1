$ErrorActionPreference = 'Stop'

Push-Location ../../
cargo run -r --example type_1_error_rate_prep -- logs/order_management.xml.gz experiments/type_1_error/om_units.csv
Pop-Location
uv run courier_t_test.py 10000 # 10000 repetitions
