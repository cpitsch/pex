# /// script
# requires-python = ">=3.14"
# dependencies = [
#     "matplotlib>=3.11.2",
#     "pandas>=3.1.1",
#     "seaborn>=0.13.2",
# ]
# ///

import argparse
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
import pandas as pd
import seaborn as sns
from matplotlib.ticker import LogLocator, MultipleLocator, NullFormatter

CANONICAL_NAMES = {
    "age_of_empires_ocel2.xml.gz": "Age of Empires",
    "bpic2017-ocel2.canonical.json.gz": "BPI17",
    "BPIC17.xml.gz": "BPI17",
    "order_management.xml.gz": "Order Management",
    "procure_to_pay.xml.gz": "Procure To Pay",
}


def load_summary_csv(deltas_dir: Path) -> pd.DataFrame:
    df = pd.concat(
        pd.read_csv(f).assign(delta=f.stem.removeprefix("delta-"))
        for f in sorted(deltas_dir.glob("delta-*.csv"))
    )
    df = df[df.notion == "stat"]

    summary = df.assign(
        log=df.log.map(lambda p: Path(p.replace("\\", "/")).name),
        # 'auto' after every number
        order=pd.to_numeric(df.delta, errors="coerce").fillna(np.inf),
    ).sort_values(["log", "order"])[
        [
            "log",
            "delta",
            "executions",
            "correctness",
            "objects",
            "events",
            "e2o",
            "simplicity",
            "total",
            "time_ms",
        ]
    ]
    return summary


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Plot executions against delta per log"
    )
    parser.add_argument(
        "deltas_dir",
        nargs="?",
        type=Path,
        default=Path("stat-out"),
        help="directory with the delta-*.csv files of stat_deltas.ps1 (default: stat-out)",
    )
    deltas_dir = parser.parse_args().deltas_dir

    df = load_summary_csv(deltas_dir)
    # Numeric, so that the x axis is spaced by value; 'auto' has no place on it
    df["delta"] = pd.to_numeric(df["delta"], errors="coerce")
    df = df.dropna(subset=["delta"])
    df["log"] = df["log"].replace(CANONICAL_NAMES)
    df = df.rename(columns={"log": "Log", "delta": "Delta", "executions": "Executions"})
    # Paper scale: fonts, lines and markers sized for a single-column figure
    sns.set_theme(context="paper", style="ticks")
    fig, ax = plt.subplots(figsize=(5.5, 2.0))  # TODO: Was 2.4
    # One marker shape per log as well, so lines on top of each other stay distinguishable
    sns.lineplot(
        df,
        x="Delta",
        y="Executions",
        hue="Log",
        style="Log",
        markers=True,
        dashes=False,
        markersize=5,
        linewidth=1.2,
        ax=ax,
    )
    ax.set(yscale="log", xlim=(0, 1.02))
    # A labelled tick every 0.1; the markers show the measured deltas
    ax.xaxis.set_major_locator(MultipleLocator(0.1))
    ax.xaxis.set_major_formatter("{x:g}")
    # Labels only at the decades; the minor ticks between them stay unlabelled
    ax.yaxis.set_major_locator(LogLocator(base=10))
    ax.yaxis.set_minor_locator(LogLocator(base=10, subs=np.arange(2, 10)))
    ax.yaxis.set_minor_formatter(NullFormatter())
    # One row above the plot, where it covers no lines
    sns.move_legend(
        ax,
        "lower center",
        bbox_to_anchor=(0.5, 1),
        ncol=df["Log"].nunique(),
        title=None,
        frameon=False,
        columnspacing=1.0,
        handletextpad=0.4,
    )
    sns.despine(ax=ax)
    fig.savefig(deltas_dir / "deltas.pdf", bbox_inches="tight")
    print(f"wrote {deltas_dir / 'deltas.pdf'}")


if __name__ == "__main__":
    main()
