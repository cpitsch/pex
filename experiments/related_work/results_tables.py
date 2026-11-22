# /// script
# requires-python = ">=3.12"
# dependencies = [
#     "jinja2>=3.1",
#     "pandas>=2.2",
# ]
# ///
"""LaTeX tables (booktabs) of the results of collect_results.py.

Usage: uv run experiments/related_work/results_tables.py [results.csv] [--out-dir DIR]
Writes executions.tex (executions per technique and log) and quality.tex (executions,
correctness, simplicity and total per log and technique) to the directory of the CSV. Runs that
did not finish show as OOM; the tables need \\usepackage{booktabs}.
"""

import argparse
from pathlib import Path

import pandas as pd

LOGS = {
    "BPIC17.xml.gz": "BPI17",
    "bpic2017-ocel2.canonical.json.gz": "BPI17",
    "age_of_empires_ocel2.xml.gz": "Age of Empires",
    "order_management.xml.gz": "Order Management",
    "procure_to_pay.xml.gz": "Procure To Pay",
}
# In table order
TECHNIQUES = {
    "cc": "Connected components",
    "leading-best": "Leading type",
    "divergence-best": "Advanced",
    "stat": "Statistical",
}
# Every run that did not finish ran out of memory in our eval; collect_results.py without --job
# reports those as missing
FAILED = "OOM"


def load(path: Path) -> pd.DataFrame:
    df = pd.read_csv(path)
    df = df[df.notion.isin(TECHNIQUES)].copy()
    name = df.log.map(lambda p: Path(p.replace("\\", "/")).name)
    df["Log"] = name.map(LOGS).fillna(name)
    df["Technique"] = pd.Categorical(
        df.notion.map(TECHNIQUES), categories=list(TECHNIQUES.values()), ordered=True
    )
    df["ok"] = df.status == "ok"
    return df


def executions_table(df: pd.DataFrame) -> str:
    cells = df.assign(
        cell=[f"{int(n):,}" if ok else FAILED for n, ok in zip(df.executions, df.ok)]
    )
    table = cells.pivot(index="Technique", columns="Log", values="cell")
    table = table.reindex(columns=sorted(table.columns)).fillna("")
    table.columns.name = None
    # The index as a column, so that its name shares the header row with the logs
    table = table.reset_index()
    return table.style.hide(axis="index").to_latex(
        hrules=True, column_format="l" + "r" * (len(table.columns) - 1)
    )


def quality_table(df: pd.DataFrame) -> str:
    rows = []
    previous = None
    for _, r in df.sort_values(["Log", "Technique"]).iterrows():
        if r.ok:
            values = [f"{int(r.executions):,}"] + [
                f"{r[c]:.2f}" for c in ("correctness", "simplicity", "total")
            ]
        else:
            values = [FAILED, "", "", ""]
        # The log only on the first row of its group
        rows.append([r.Log if r.Log != previous else "", r.Technique, *values])
        previous = r.Log
    table = pd.DataFrame(
        rows,
        columns=["Log", "Technique", "Executions", "Correctness", "Simplicity", "Total"],
    )
    latex = table.style.hide(axis="index").to_latex(hrules=True, column_format="llrrrr")
    # A rule before each log but the first: data rows of a new log start with its name
    lines = latex.splitlines()
    body = lines.index("\\midrule") + 1
    for i in range(len(lines) - 1, body, -1):
        if lines[i].split("&")[0].strip() and "&" in lines[i]:
            lines.insert(i, "\\midrule")
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("results", nargs="?", type=Path, default=Path("results.csv"))
    parser.add_argument("--out-dir", type=Path, help="default: the directory of the CSV")
    args = parser.parse_args()
    out_dir = args.out_dir or args.results.parent

    df = load(args.results)
    for name, latex in [
        ("executions.tex", executions_table(df)),
        ("quality.tex", quality_table(df)),
    ]:
        (out_dir / name).write_text(latex, encoding="utf-8")
        print(f"% {out_dir / name}\n{latex}")


if __name__ == "__main__":
    main()
