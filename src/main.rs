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

use pex::{
    Quality, compute_variants, extract_by_connected_components, extract_by_divergence,
    extract_by_divergence_best, extract_by_flattening, extract_by_leading_type,
    extract_by_pruned_components, quality,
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
    /// Run every case notion for every object type and compare their quality
    Compare {
        /// Case notion to leave out; can be repeated
        #[arg(long, value_enum)]
        skip: Vec<NotionKind>,
        /// Also count variants (slow and memory-heavy for leading type)
        #[arg(long)]
        variants: bool,
        /// Also append each result to this CSV file, writing the header if the file is new
        #[arg(long)]
        csv: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum NotionKind {
    Cc,
    Leading,
    Flattening,
    Divergence,
    Pruned,
}

impl NotionKind {
    fn name(self) -> &'static str {
        match self {
            NotionKind::Cc => "cc",
            NotionKind::Leading => "leading",
            NotionKind::Flattening => "flattening",
            NotionKind::Divergence => "divergence",
            NotionKind::Pruned => "pruned",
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
}

fn print_header(variants: bool) {
    let mut line = format!(
        "{:<11} {:<12} {:>10} {:>11} {:>7} {:>7} {:>7} {:>10} {:>7} {:>10}",
        "notion", "type", "executions", "correctness", "objects", "events", "e2o", "simplicity",
        "total", "time"
    );
    if variants {
        line += &format!(" {:>8} {:>13}", "variants", "variant time");
    }
    println!("{line}");
}

fn print_row(row: &Row) {
    let q = &row.quality;
    let mut line = format!(
        "{:<11} {:<12} {:>10} {:>11.3} {:>7.3} {:>7.3} {:>7.3} {:>10.3} {:>7.3} {:>10}",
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
                          total,time_ms,variants,variant_time_ms";

/// One CSV line for `row`, with times in milliseconds and the variant columns empty if not
/// computed, so files from runs with and without `--variants` share one header
fn csv_row(log: &str, row: &Row) -> String {
    let q = &row.quality;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let (n_variants, variant_time) = match row.variants {
        Some((n, time)) => (n.to_string(), format!("{:.3}", ms(time))),
        None => (String::new(), String::new()),
    };
    format!(
        "{},{},{},{},{},{},{},{},{},{},{:.3},{},{}",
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
        variant_time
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

/// Run every notion not in `skip` for every object type (cc and pruned once), printing each
/// result as it finishes, then all of them sorted by total quality. Fast notions run first.
/// With `variants`, also counts the variants of each result. With `csv`, each result is also
/// written to that file as soon as it finishes, so an aborted run keeps its finished rows.
fn compare(
    locel: &SlimLinkedOCEL,
    log: &str,
    skip: &[NotionKind],
    variants: bool,
    mut csv: Option<&mut File>,
) -> io::Result<()> {
    let notions = [
        NotionKind::Cc,
        NotionKind::Pruned,
        NotionKind::Flattening,
        NotionKind::Divergence,
        NotionKind::Leading,
    ];
    let mut runs: Vec<(NotionKind, Option<&str>)> = Vec::new();
    for notion in notions.into_iter().filter(|n| !skip.contains(n)) {
        if matches!(notion, NotionKind::Cc | NotionKind::Pruned) {
            runs.push((notion, None));
        } else {
            runs.extend(locel.get_ob_types().map(|t| (notion, Some(t))));
        }
    }

    print_header(variants);
    let mut rows = Vec::with_capacity(runs.len());
    for (notion, ob_type) in runs {
        let start = Instant::now();
        let executions = match (notion, ob_type) {
            (NotionKind::Cc, _) => extract_by_connected_components(locel),
            (NotionKind::Pruned, _) => extract_by_pruned_components(locel),
            (NotionKind::Leading, Some(t)) => extract_by_leading_type(locel, t),
            (NotionKind::Flattening, Some(t)) => extract_by_flattening(locel, t),
            (NotionKind::Divergence, Some(t)) => extract_by_divergence(locel, t),
            (_, None) => unreachable!("only cc and pruned run without a type"),
        };
        let time = start.elapsed();
        let variants = variants.then(|| {
            let start = Instant::now();
            let n_variants = compute_variants(&executions, locel).len();
            (n_variants, start.elapsed())
        });
        let row = Row {
            notion,
            ob_type,
            n_executions: executions.len(),
            quality: quality(&executions, locel),
            time,
            variants,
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
    skip: &[NotionKind],
    variants: bool,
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
                compare(&locel, &name, skip, variants, csv.as_deref_mut())?;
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

fn exit_with(message: impl Display) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

fn main() {
    let args = Args::parse();
    let path = args.path.as_path();

    if let Some(Notion::Compare { skip, variants, csv }) = &args.notion {
        let mut csv = csv
            .as_deref()
            .map(open_csv)
            .transpose()
            .unwrap_or_else(|e| exit_with(format!("could not open the CSV file: {e}")));
        let n_failed = if path.is_dir() {
            compare_dir(path, skip, *variants, csv.as_mut())
        } else {
            let locel = load(path).unwrap_or_else(|e| exit_with(e));
            let name = path.display().to_string();
            compare(&locel, &name, skip, *variants, csv.as_mut()).map(|()| 0)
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

    // Extract process executions with the chosen case notion
    let executions_start = Instant::now();
    let executions = match &args.notion {
        None | Some(Notion::Cc) => extract_by_connected_components(&locel),
        Some(Notion::Leading { object_type }) => extract_by_leading_type(&locel, object_type),
        Some(Notion::Flattening { object_type }) => extract_by_flattening(&locel, object_type),
        Some(Notion::Divergence { start_type: Some(t) }) => extract_by_divergence(&locel, t),
        Some(Notion::Divergence { start_type: None }) => {
            let Some((start_type, _, executions)) = extract_by_divergence_best(&locel) else {
                eprintln!("error: the log has no object types");
                std::process::exit(1);
            };
            println!("Best start type: {start_type}\n");
            executions
        }
        Some(Notion::Pruned) => extract_by_pruned_components(&locel),
        Some(Notion::Compare { .. }) => unreachable!("handled above"),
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
