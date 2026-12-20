use std::borrow::Cow;
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand, ValueEnum};
use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
};
use process_mining::core::io::Importable;

use pex::extract::stat_founded::{self, Decision, StatFounded, extract_by_statistical_test};
use pex::{
    Quality, compute_variants, extract_by_connected_components, extract_by_divergence,
    extract_by_divergence_best, extract_by_flattening, extract_by_leading_type,
    extract_by_leading_type_best, extract_by_pruned_components, quality,
};

/// Extract process executions from an OCEL log, print their quality and group them into variants
#[derive(Parser)]
struct Args {
    /// Path to an OCEL file (.xml, .json, .jsonocel, .xmlocel, optionally .gz), or for compare a
    /// directory, whose log files are compared one after another
    path: PathBuf,
    /// Case notion, connected components if omitted
    #[command(subcommand)]
    notion: Option<Notion>,
    /// Skip the variant computation
    #[arg(long, global = true)]
    no_variants: bool,
}

#[derive(Subcommand)]
enum Notion {
    /// Connected components
    Cc,
    /// Leading type: one case per object of the type
    Leading { object_type: String },
    /// Flattening: one case per object of the type, without other objects
    Flattening { object_type: String },
    /// van Detten's advanced notion; without a type, the start type with the best quality
    Divergence { start_type: Option<String> },
    /// Connected components after pruning E2O edges whose object type diverges on the activity
    Pruned,
    /// Statistically founded: connected components after cutting the classes of relationships
    /// that a one-sided equivalence test shows to add negligible dependence
    Stat {
        /// Level of Holm's procedure across classes
        #[arg(long, default_value_t = 0.05)]
        alpha: f64,
        /// Tolerated variance inflation, giving the margin (κ - 1) / (m̄ - 1)
        #[arg(long, default_value_t = 1.1)]
        kappa: f64,
        /// A fixed margin instead of the one from kappa
        #[arg(long)]
        delta: Option<f64>,
        /// Seed for sampling pairs in large neighborhoods and strata
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Only objects in a single reference unit are rows
        #[arg(long)]
        single_unit_rows: bool,
        /// Drop E2O classes that recorded O2O relationships recompute, as connections
        #[arg(long)]
        drop_implied: bool,
    },
    /// Run every case notion for every object type and compare their quality
    Compare {
        /// Case notion to leave out; can be repeated
        #[arg(long, value_enum, conflicts_with = "only")]
        skip: Vec<NotionKind>,
        /// Case notion to run, leaving out all others; can be repeated
        #[arg(long, value_enum)]
        only: Vec<NotionKind>,
        /// Also count variants (slow and memory-heavy for leading type)
        #[arg(long)]
        variants: bool,
        /// Also append each result to this CSV file, writing the header if the file is new
        #[arg(long)]
        csv: Option<PathBuf>,
        /// Only print the runs, one per line, without running them: log, notion and type (empty
        /// for notions without one), tab-separated, as arguments for compare-one
        #[arg(long)]
        list_runs: bool,
        #[command(flatten)]
        stat: StatOpts,
    },
    /// Run one case notion, on one object type for leading, flattening and divergence, and
    /// print its row of the compare table
    CompareOne {
        notion: NotionKind,
        /// Object type, required for leading, flattening and divergence
        object_type: Option<String>,
        /// Also count variants (slow and memory-heavy for leading type)
        #[arg(long)]
        variants: bool,
        /// Also append the result to this CSV file, writing the header if the file is new
        #[arg(long)]
        csv: Option<PathBuf>,
        #[command(flatten)]
        stat: StatOpts,
    },
}

/// The options of compare for stat
#[derive(clap::Args)]
struct StatOpts {
    /// A fixed margin for stat instead of the one from kappa
    #[arg(long)]
    delta: Option<f64>,
    /// For stat: only objects in a single reference unit are rows
    #[arg(long)]
    single_unit_rows: bool,
    /// For stat: drop E2O classes that recorded O2O relationships recompute
    #[arg(long)]
    drop_implied: bool,
}

impl StatOpts {
    fn config(&self) -> stat_founded::Config {
        stat_founded::Config {
            delta: self.delta,
            single_unit_rows: self.single_unit_rows,
            drop_implied: self.drop_implied,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum NotionKind {
    Cc,
    Leading,
    /// Leading type with the leading type of the best total quality
    LeadingBest,
    Flattening,
    Divergence,
    /// Divergence with the start type of the best total quality
    DivergenceBest,
    Pruned,
    Stat,
}

impl NotionKind {
    /// The order in which compare runs them
    const COMPARE_ORDER: [NotionKind; 8] = [
        NotionKind::Cc,
        NotionKind::Pruned,
        NotionKind::Flattening,
        NotionKind::Divergence,
        NotionKind::DivergenceBest,
        NotionKind::Stat,
        NotionKind::Leading,
        NotionKind::LeadingBest,
    ];

    fn name(self) -> &'static str {
        match self {
            NotionKind::Cc => "cc",
            NotionKind::Leading => "leading",
            NotionKind::LeadingBest => "leading-best",
            NotionKind::Flattening => "flattening",
            NotionKind::Divergence => "divergence",
            NotionKind::DivergenceBest => "divergence-best",
            NotionKind::Pruned => "pruned",
            NotionKind::Stat => "stat",
        }
    }
}

fn print_quality(q: &Quality) {
    println!(
        "  correctness {:.3} (objects {:.3}, events {:.3}, e2o {:.3}), simplicity {:.3}, total {:.3}",
        q.correctness, q.objects, q.events, q.e2o, q.simplicity, q.total
    );
}

struct Row<'a> {
    notion: NotionKind,
    ob_type: Option<&'a str>,
    n_executions: usize,
    quality: Quality,
    time: Duration,
    /// Number of variants and the time to compute them, if requested
    variants: Option<(usize, Duration)>,
    /// The class decisions, for stat
    stat: Option<StatClasses>,
}

/// The classes of a stat run by decision, described, and the dropped classes
struct StatClasses {
    structural: Vec<String>,
    untestable: Vec<String>,
    context: Vec<String>,
    kept: Vec<String>,
    cut: Vec<String>,
    dropped: Vec<String>,
}

impl StatClasses {
    fn of(locel: &SlimLinkedOCEL, result: &StatFounded) -> Self {
        let with = |d: Decision| -> Vec<String> {
            result
                .classes
                .iter()
                .zip(&result.decisions)
                .filter(|&(_, &x)| x == d)
                .map(|(c, _)| c.describe(locel))
                .collect()
        };
        let dropped = result
            .dropped
            .iter()
            .map(|d| {
                let via = d.via.join(" ");
                format!(
                    "({}, {}, {}) from {} via {via}",
                    d.activity, d.qualifier, d.object_type, d.from
                )
            })
            .collect();
        StatClasses {
            structural: with(Decision::Structural),
            untestable: with(Decision::Untestable),
            context: with(Decision::Context),
            kept: with(Decision::Kept),
            cut: with(Decision::Cut),
            dropped,
        }
    }

    /// The lists in CSV order: counts first, then the `; `-joined descriptions
    fn lists(&self) -> [&Vec<String>; 6] {
        [
            &self.structural,
            &self.untestable,
            &self.context,
            &self.kept,
            &self.cut,
            &self.dropped,
        ]
    }
}

fn print_header(variants: bool) {
    let mut line = format!(
        "{:<15} {:<12} {:>10} {:>11} {:>7} {:>7} {:>7} {:>10} {:>7} {:>10}",
        "notion",
        "type",
        "executions",
        "correctness",
        "objects",
        "events",
        "e2o",
        "simplicity",
        "total",
        "time"
    );
    if variants {
        line += &format!(" {:>8} {:>13}", "variants", "variant time");
    }
    println!("{line}");
}

fn print_row(row: &Row) {
    let q = &row.quality;
    let mut line = format!(
        "{:<15} {:<12} {:>10} {:>11.3} {:>7.3} {:>7.3} {:>7.3} {:>10.3} {:>7.3} {:>10}",
        row.notion.name(),
        row.ob_type.unwrap_or("-"),
        row.n_executions,
        q.correctness,
        q.objects,
        q.events,
        q.e2o,
        q.simplicity,
        q.total,
        format!("{:.2?}", row.time)
    );
    if let Some((n_variants, time)) = row.variants {
        line += &format!(" {:>8} {:>13}", n_variants, format!("{time:.2?}"));
    }
    println!("{line}");
}

/// Quote a CSV field if it contains a comma, quote or line break
fn csv_field(s: &str) -> Cow<'_, str> {
    if s.contains([',', '"', '\n', '\r']) {
        Cow::Owned(format!("\"{}\"", s.replace('"', "\"\"")))
    } else {
        Cow::Borrowed(s)
    }
}

const CSV_HEADER: &str = "log,notion,type,executions,correctness,objects,events,e2o,simplicity,\
                          total,time_ms,variants,variant_time_ms,\
                          structural,untestable,context,kept,cut,dropped,\
                          structural_classes,untestable_classes,context_classes,kept_classes,\
                          cut_classes,dropped_cells";

/// One CSV line for `row`, with times in milliseconds and the variant and stat columns empty if
/// not computed, so files from all runs share one header
fn csv_row(log: &str, row: &Row) -> String {
    let q = &row.quality;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let (n_variants, variant_time) = match row.variants {
        Some((n, time)) => (n.to_string(), format!("{:.3}", ms(time))),
        None => (String::new(), String::new()),
    };
    let stat = match &row.stat {
        Some(s) => {
            let counts = s.lists().map(|l| l.len().to_string());
            let names = s.lists().map(|l| csv_field(&l.join("; ")).into_owned());
            format!("{},{}", counts.join(","), names.join(","))
        }
        None => ",".repeat(11),
    };
    format!(
        "{},{},{},{},{},{},{},{},{},{},{:.3},{},{},{}",
        csv_field(log),
        row.notion.name(),
        csv_field(row.ob_type.unwrap_or("")),
        row.n_executions,
        q.correctness,
        q.objects,
        q.events,
        q.e2o,
        q.simplicity,
        q.total,
        ms(row.time),
        n_variants,
        variant_time,
        stat
    )
}

/// Open `path` for appending, writing the header if the file is new or empty
fn open_csv(path: &Path) -> io::Result<File> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    if file.metadata()?.len() == 0 {
        writeln!(file, "{CSV_HEADER}")?;
    }
    Ok(file)
}

/// The runs of the `notions`: once for cc, pruned, stat and the best ones, otherwise once per
/// object type
fn runs<'a>(
    locel: &'a SlimLinkedOCEL,
    notions: &[NotionKind],
) -> Vec<(NotionKind, Option<&'a str>)> {
    use NotionKind::*;
    let mut runs = Vec::new();
    for &notion in notions {
        if matches!(notion, Cc | Pruned | Stat | LeadingBest | DivergenceBest) {
            runs.push((notion, None));
        } else {
            runs.extend(locel.get_ob_types().map(|t| (notion, Some(t))));
        }
    }
    runs
}

/// Run `notion`, on `ob_type` for the per-type notions, and evaluate it, counting variants with
/// `variants`. `None` for a best notion on a log without object types.
fn run<'a>(
    locel: &'a SlimLinkedOCEL,
    notion: NotionKind,
    ob_type: Option<&'a str>,
    variants: bool,
    stat_cfg: &stat_founded::Config,
) -> Option<Row<'a>> {
    use NotionKind::*;
    let start = Instant::now();
    // The best notions return the chosen type and the quality they computed to choose it;
    // their time includes extracting and evaluating every type
    let mut stat = None;
    let (ob_type, executions, q) = match (notion, ob_type) {
        (Cc, _) => (None, extract_by_connected_components(locel), None),
        (Pruned, _) => (None, extract_by_pruned_components(locel), None),
        (Stat, _) => {
            let result = extract_by_statistical_test(locel, stat_cfg);
            // Debug output, on stderr so that the table on stdout stays intact
            // eprint!("{}", stat_summary(locel, &result, stat_cfg.alpha));
            stat = Some(StatClasses::of(locel, &result));
            (None, result.executions, None)
        }
        (LeadingBest | DivergenceBest, _) => {
            let best = if notion == LeadingBest {
                extract_by_leading_type_best(locel)
            } else {
                extract_by_divergence_best(locel)
            };
            let (t, q, executions) = best?;
            (Some(t), executions, Some(q))
        }
        (Leading, Some(t)) => (Some(t), extract_by_leading_type(locel, t), None),
        (Flattening, Some(t)) => (Some(t), extract_by_flattening(locel, t), None),
        (Divergence, Some(t)) => (Some(t), extract_by_divergence(locel, t), None),
        (_, None) => unreachable!("only cc, pruned, stat and the best ones run without a type"),
    };
    let time = start.elapsed();
    let variants = variants.then(|| {
        let start = Instant::now();
        let n_variants = compute_variants(&executions, locel).len();
        (n_variants, start.elapsed())
    });
    Some(Row {
        notion,
        ob_type,
        n_executions: executions.len(),
        quality: q.unwrap_or_else(|| quality(&executions, locel)),
        time,
        variants,
        stat,
    })
}

/// Run the `notions` for every object type (cc, pruned, stat and the best ones once), printing
/// each result as it finishes, then all of them sorted by total quality. With `variants`, also
/// counts the variants of each result. With `csv`, each result is also written to that file as
/// soon as it finishes, so an aborted run keeps its finished rows. `stat` runs with `stat_cfg`.
fn compare(
    locel: &SlimLinkedOCEL,
    log: &str,
    notions: &[NotionKind],
    variants: bool,
    stat_cfg: &stat_founded::Config,
    mut csv: Option<&mut File>,
) -> io::Result<()> {
    let runs = runs(locel, notions);
    print_header(variants);
    let mut rows = Vec::with_capacity(runs.len());
    for (notion, ob_type) in runs {
        let Some(row) = run(locel, notion, ob_type, variants, stat_cfg) else {
            continue;
        };
        print_row(&row);
        if let Some(file) = csv.as_deref_mut() {
            writeln!(file, "{}", csv_row(log, &row))?;
        }
        rows.push(row);
    }

    rows.sort_by(|a, b| b.quality.total.total_cmp(&a.quality.total));
    println!("\nBy total quality:");
    print_header(variants);
    for row in &rows {
        print_row(row);
    }
    Ok(())
}

/// Whether `path` has an extension the importer reads without extra features
fn is_log_file(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    [".json", ".jsonocel", ".xml", ".xmlocel"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// The log files directly in `dir`, sorted by path
fn log_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut logs = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file() && is_log_file(&path) {
            logs.push(path);
        }
    }
    logs.sort();
    Ok(logs)
}

/// Run [`compare`] on every log file in `dir`, continuing past logs that fail to load.
/// Returns the number of those.
fn compare_dir(
    dir: &Path,
    notions: &[NotionKind],
    variants: bool,
    stat_cfg: &stat_founded::Config,
    mut csv: Option<&mut File>,
) -> io::Result<usize> {
    let logs = log_files(dir)
        .unwrap_or_else(|e| exit_with(format!("could not read '{}': {e}", dir.display())));
    if logs.is_empty() {
        eprintln!("warning: no log files in '{}'", dir.display());
    }
    let mut failed = Vec::new();
    for (i, log) in logs.iter().enumerate() {
        if i > 0 {
            println!("\n");
        }
        match load(log) {
            Ok(locel) => {
                let name = log.display().to_string();
                compare(
                    &locel,
                    &name,
                    notions,
                    variants,
                    stat_cfg,
                    csv.as_deref_mut(),
                )?;
            }
            Err(e) => {
                eprintln!("error: {e}");
                failed.push(log);
            }
        }
    }
    if !failed.is_empty() {
        eprintln!("\nFailed to load {} of {} logs:", failed.len(), logs.len());
        for log in &failed {
            eprintln!("  {}", log.display());
        }
    }
    Ok(failed.len())
}

/// Load an OCEL (format inferred from the file extension) and print its size
fn load(path: &Path) -> Result<SlimLinkedOCEL, String> {
    let locel = SlimLinkedOCEL::import_from_path(path)
        .map_err(|e| format!("could not load '{}': {e}", path.display()))?;
    println!("Loaded: {}", path.display());
    println!("  Events:  {}", locel.get_num_evs());
    println!("  Objects: {}", locel.get_num_obs());
    println!();
    Ok(locel)
}

/// Counts of classes by outcome, the tested classes sorted by p-value with Holm's thresholds,
/// and why the untestable classes could not be tested
fn stat_summary(locel: &SlimLinkedOCEL, result: &StatFounded, alpha: f64) -> String {
    let types: Vec<&str> = locel.get_ob_types().collect();
    let count = |d: Decision| result.decisions.iter().filter(|&&x| x == d).count();
    let rows_of = |c: usize| result.results.iter().filter(move |r| r.class == c);
    let mut tested: Vec<(usize, f64)> = result
        .p_values
        .iter()
        .enumerate()
        .filter_map(|(c, p)| p.map(|p| (c, p)))
        .collect();
    tested.sort_by(|a, b| a.1.total_cmp(&b.1));

    let mut out = format!(
        "stat: {} classes: {} structural, {} untestable, {} context, {} tested ({} kept, {} cut)\n",
        result.classes.len(),
        count(Decision::Structural),
        count(Decision::Untestable),
        count(Decision::Context),
        tested.len(),
        count(Decision::Kept),
        count(Decision::Cut),
    );
    for d in &result.dropped {
        out += &format!(
            "stat: dropped ({}, {}, {}): follows {} via {}\n",
            d.activity,
            d.qualifier,
            d.object_type,
            d.from,
            d.via.join(", ")
        );
    }
    out += &format!(
        "stat: {} reference units, {} executions\n",
        result.reference_units.len(),
        result.executions.len()
    );
    let m = tested.len();
    for (i, &(c, p)) in tested.iter().enumerate() {
        let worst = rows_of(c)
            .filter(|r| !r.implied)
            .max_by(|a, b| a.p_value.total_cmp(&b.p_value))
            .unwrap();
        out += &format!(
            "stat:   p {p:.4} (Holm {:.4}) {:<4} {:<50} max at {}: rho {:.4}, delta {:.4}, \
             se {:.4}, g {}\n",
            alpha / (m - i) as f64,
            format!("{:?}", result.decisions[c]),
            result.classes[c].describe(locel),
            types[worst.row_type],
            worst.rho,
            worst.delta,
            worst.se,
            worst.n_groups
        );
    }
    for c in (0..result.classes.len()).filter(|&c| result.decisions[c] == Decision::Untestable) {
        let why: Vec<String> = rows_of(c)
            .filter(|r| !r.testable && !r.implied)
            .map(|r| {
                let why = if r.n_used_pairs == 0.0 {
                    "no baseline pairs".to_string()
                } else if r.t0 == 0.0 {
                    "T0 = 0".to_string()
                } else {
                    format!("g = {}", r.n_groups)
                };
                format!("{}: {why}", types[r.row_type])
            })
            .collect();
        let why = if why.is_empty() {
            "no test pairs".to_string()
        } else {
            why.join(", ")
        };
        out += &format!(
            "stat:   untestable {:<50} {why}\n",
            result.classes[c].describe(locel)
        );
    }
    for c in (0..result.classes.len()).filter(|&c| result.decisions[c] == Decision::Context) {
        let implied: Vec<&str> = rows_of(c).map(|r| types[r.row_type]).collect();
        out += &format!(
            "stat:   context    {:<50} implied for {}\n",
            result.classes[c].describe(locel),
            implied.join(", ")
        );
    }
    out
}

/// Print the decision for every class and the test result for every row type
fn print_stat(locel: &SlimLinkedOCEL, result: &StatFounded) {
    let types: Vec<&str> = locel.get_ob_types().collect();
    let count = |d: Decision| result.decisions.iter().filter(|&&x| x == d).count();
    println!(
        "Classes: {} ({} structural, {} untestable, {} context, {} kept, {} cut)",
        result.classes.len(),
        count(Decision::Structural),
        count(Decision::Untestable),
        count(Decision::Context),
        count(Decision::Kept),
        count(Decision::Cut)
    );
    println!(
        "{:<55} {:>10} {:>8} | {:<12} {:>6} {:>9} {:>9} {:>5} {:>7} {:>7} {:>7} {:>7}",
        "class",
        "decision",
        "p_c",
        "row type",
        "rows",
        "|P|",
        "|P*|",
        "g",
        "rho",
        "delta",
        "se",
        "p"
    );
    for (c, class) in result.classes.iter().enumerate() {
        let decision = format!("{:?}", result.decisions[c]);
        let p_c = result.p_values[c].map_or(String::new(), |p| format!("{p:.4}"));
        let head = format!("{:<55} {decision:>10} {p_c:>8}", class.describe(locel));
        let rows: Vec<_> = result.results.iter().filter(|r| r.class == c).collect();
        if rows.is_empty() {
            println!("{head}");
        }
        for (i, r) in rows.into_iter().enumerate() {
            let head = if i == 0 {
                &head
            } else {
                &" ".repeat(head.chars().count())
            };
            if r.implied {
                println!(
                    "{head} | {:<12} {:>6} implied: abstains",
                    types[r.row_type], r.n_rows
                );
                continue;
            }
            println!(
                "{head} | {:<12} {:>6} {:>9.0} {:>9.0} {:>5} {:>7.4} {:>7.4} {:>7.4} {:>7.4}",
                types[r.row_type],
                r.n_rows,
                r.n_test_pairs,
                r.n_used_pairs,
                r.n_groups,
                r.rho,
                r.delta,
                r.se,
                r.p_value
            );
        }
    }
    println!("Reference units: {}", result.reference_units.len());
    println!("Joining objects: {}\n", result.joining_objects.len());
}

fn exit_with(message: impl Display) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

fn main() {
    let args = Args::parse();
    let path = args.path.as_path();

    if let Some(Notion::Compare {
        skip,
        only,
        variants,
        csv,
        list_runs,
        stat,
    }) = &args.notion
    {
        // In the order compare runs them: fast notions first
        let notions: Vec<NotionKind> = NotionKind::COMPARE_ORDER
            .into_iter()
            .filter(|n| {
                if only.is_empty() {
                    !skip.contains(n)
                } else {
                    only.contains(n)
                }
            })
            .collect();
        if *list_runs {
            let logs = if path.is_dir() {
                log_files(path).unwrap_or_else(|e| {
                    exit_with(format!("could not read '{}': {e}", path.display()))
                })
            } else {
                vec![path.to_path_buf()]
            };
            // Without load, whose messages would end up between the runs on stdout
            for log in &logs {
                let locel = SlimLinkedOCEL::import_from_path(log).unwrap_or_else(|e| {
                    exit_with(format!("could not load '{}': {e}", log.display()))
                });
                for (notion, ob_type) in runs(&locel, &notions) {
                    println!(
                        "{}\t{}\t{}",
                        log.display(),
                        notion.name(),
                        ob_type.unwrap_or("")
                    );
                }
            }
            return;
        }
        let stat_cfg = stat.config();
        let mut csv = csv
            .as_deref()
            .map(open_csv)
            .transpose()
            .unwrap_or_else(|e| exit_with(format!("could not open the CSV file: {e}")));
        let n_failed = if path.is_dir() {
            compare_dir(path, &notions, *variants, &stat_cfg, csv.as_mut())
        } else {
            let locel = load(path).unwrap_or_else(|e| exit_with(e));
            let name = path.display().to_string();
            compare(&locel, &name, &notions, *variants, &stat_cfg, csv.as_mut()).map(|()| 0)
        };
        match n_failed {
            Ok(0) => {}
            Ok(_) => std::process::exit(1),
            Err(e) => exit_with(format!("could not write the CSV file: {e}")),
        }
        return;
    }

    if path.is_dir() {
        exit_with("only compare accepts a directory");
    }
    let locel = load(path).unwrap_or_else(|e| exit_with(e));

    if let Some(Notion::CompareOne {
        notion,
        object_type,
        variants,
        csv,
        stat,
    }) = &args.notion
    {
        let per_type = matches!(
            notion,
            NotionKind::Leading | NotionKind::Flattening | NotionKind::Divergence
        );
        match object_type {
            Some(_) if !per_type => exit_with(format!("{} takes no object type", notion.name())),
            None if per_type => exit_with(format!("{} needs an object type", notion.name())),
            Some(t) if !locel.get_ob_types().any(|u| u == t) => {
                exit_with(format!("the log has no object type '{t}'"))
            }
            _ => {}
        }
        let Some(row) = run(
            &locel,
            *notion,
            object_type.as_deref(),
            *variants,
            &stat.config(),
        ) else {
            exit_with("the log has no object types");
        };
        print_header(*variants);
        print_row(&row);
        if let Some(csv) = csv {
            open_csv(csv)
                .and_then(|mut file| {
                    writeln!(file, "{}", csv_row(&path.display().to_string(), &row))
                })
                .unwrap_or_else(|e| exit_with(format!("could not write the CSV file: {e}")));
        }
        return;
    }

    // Extract process executions with the chosen case notion
    let executions_start = Instant::now();
    let executions = match &args.notion {
        None | Some(Notion::Cc) => extract_by_connected_components(&locel),
        Some(Notion::Leading { object_type }) => extract_by_leading_type(&locel, object_type),
        Some(Notion::Flattening { object_type }) => extract_by_flattening(&locel, object_type),
        Some(Notion::Divergence {
            start_type: Some(t),
        }) => extract_by_divergence(&locel, t),
        Some(Notion::Divergence { start_type: None }) => {
            let Some((start_type, _, executions)) = extract_by_divergence_best(&locel) else {
                eprintln!("error: the log has no object types");
                std::process::exit(1);
            };
            println!("Best start type: {start_type}\n");
            executions
        }
        Some(Notion::Pruned) => extract_by_pruned_components(&locel),
        Some(Notion::Stat {
            alpha,
            kappa,
            delta,
            seed,
            single_unit_rows,
            drop_implied,
        }) => {
            let cfg = stat_founded::Config {
                alpha: *alpha,
                kappa: *kappa,
                delta: *delta,
                seed: *seed,
                single_unit_rows: *single_unit_rows,
                drop_implied: *drop_implied,
                ..Default::default()
            };
            let result = extract_by_statistical_test(&locel, &cfg);
            print_stat(&locel, &result);
            print!("{}", stat_summary(&locel, &result, cfg.alpha));
            result.executions
        }
        Some(Notion::Compare { .. } | Notion::CompareOne { .. }) => unreachable!("handled above"),
    };
    let executions_dur = executions_start.elapsed();
    println!("Executions: {}", executions.len());
    println!("\tin.. {executions_dur:#?}");
    print_quality(&quality(&executions, &locel));
    println!();

    if args.no_variants {
        return;
    }

    // Group into variants, sorted by frequency descending
    let variants_start = Instant::now();
    let mut variants = compute_variants(&executions, &locel);
    variants.sort_by_key(|v| std::cmp::Reverse(v.executions.len()));
    let variants_dur = variants_start.elapsed();
    println!("Variants: {}", variants.len());
    println!("\tin.. {variants_dur:#?}");
}
