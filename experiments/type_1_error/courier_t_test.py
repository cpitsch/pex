# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "numpy>=2.0",
#     "pandas>=2.2",
#     "scipy>=1.13",
#     "tqdm>=4.66",
# ]
# ///
"""Simulated A/B test of couriers.
- Each package randomly gets courier 0 or 1 at random.
- Only orders are considered for which all its packages have the same courier
- Failed-delivery-rate compared using two-sided t-test using jackknife standard error and alpha 5%

Usage: uv run experiments/type_1_error/courier_t_test.py [repetitions]

- Requires `om_units.csv` to be next to this script. See `full_run.ps1`
"""

import sys
from pathlib import Path

import numpy as np
import pandas as pd
from scipy import stats
from tqdm import tqdm

ORDERS = Path(__file__).parent / "om_units.csv"


def p_value(y, x, g):
    """Two-sided t-test of the difference in means of y between x = 1 and x = 0, with the
    jackknife standard error over the groups g"""
    _, g = np.unique(g, return_inverse=True)
    G = g.max() + 1
    n1 = np.bincount(g, weights=x, minlength=G)
    n0 = np.bincount(g, weights=1 - x, minlength=G)
    s1 = np.bincount(g, weights=y * x, minlength=G)
    s0 = np.bincount(g, weights=y * (1 - x), minlength=G)
    diff = s1.sum() / n1.sum() - s0.sum() / n0.sum()
    # Replicate k: the difference without the orders of case k
    m1, m0 = n1.sum() - n1, n0.sum() - n0
    if (m1 == 0).any() or (m0 == 0).any():
        return 1.0  # without some case, one group is empty
    replicates = (s1.sum() - s1) / m1 - (s0.sum() - s0) / m0
    se = np.sqrt((G - 1) / G * ((replicates - replicates.mean()) ** 2).sum())
    return 2 * stats.t.sf(abs(diff) / se, G - 1)


def main() -> None:
    d = pd.read_csv(ORDERS)
    pk = [np.array(str(p).split(";"), dtype=int) for p in d.packages]
    y_all = d.failed.to_numpy(float)
    print(f"{len(d)} orders, failed rate {y_all.mean():.3f}")

    rng = np.random.default_rng(1337)
    packages = np.unique(np.concatenate(pk))
    cases = {
        "leading": d.leading.to_numpy(),
        "stat": d.stat.to_numpy(),
        "advanced": d.advanced.to_numpy(),
    }
    draws = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
    rej = {k: 0 for k in cases}
    kept = []
    for _ in tqdm(range(draws), desc="repetitions"):
        while True:
            b = dict(zip(packages, rng.random(len(packages)) < 0.5))
            share = np.array([np.mean([b[p] for p in ps]) for ps in pk])
            keep = (share == 0) | (share == 1)
            x = share[keep]
            if 0 < x.mean() < 1:
                break
        kept.append(keep.sum())
        for k, g in cases.items():
            rej[k] += p_value(y_all[keep], x, g[keep]) <= 0.05
    band = 1.96 * np.sqrt(0.05 * 0.95 / draws)
    print(f"orders kept per repetition: mean {np.mean(kept):.0f}")
    print(
        f"\nfalse positives, {draws} repetitions (calibrated: {5 - 100 * band:.1f}-"
        f"{5 + 100 * band:.1f} %)"
    )
    for k, r in rej.items():
        print(f"  {k:<9} {r / draws:.2%}")


if __name__ == "__main__":
    main()
