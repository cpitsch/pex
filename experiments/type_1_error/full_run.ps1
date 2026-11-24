$ErrorActionPreference = 'Stop'

cargo run -r --example type_1_error_rate_prep -- ../../logs/order_management.xml.gz om_units.csv
uv run courier_t_test.py 10000 # 10000 repetitions
