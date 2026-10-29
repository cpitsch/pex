use std::time::Instant;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
};
use process_mining::core::io::Importable;

use pex::{
    Quality, compute_variants, extract_by_connected_components, extract_by_divergence,
    extract_by_divergence_best, extract_by_flattening, extract_by_leading_type, quality,
};

const USAGE: &str = "\
Usage: pex <path> [<notion>] [--no-variants]

  <path>     Path to an OCEL file (.xml, .json, .ocel.json, optionally .gz)
  <notion>   cc                   connected components (default)
             leading <type>       leading type
             flattening <type>    one case per object of <type>
             divergence [<type>]  van Detten's advanced notion; without <type>,
                                  the start type with the best quality
  --no-variants  skip the variant computation";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(1);
}

fn print_quality(q: &Quality) {
    println!(
        "  correctness {:.3} (objects {:.3}, events {:.3}, e2o {:.3}), simplicity {:.3}, total {:.3}",
        q.correctness, q.objects, q.events, q.e2o, q.simplicity, q.total
    );
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let no_variants = args.iter().any(|a| a == "--no-variants");
    args.retain(|a| a != "--no-variants");
    let (path, notion) = match args.split_first() {
        Some((path, notion)) => (path, notion),
        None => usage(),
    };
    let valid = match notion {
        [] => true,
        [n] => n == "cc" || n == "divergence",
        [n, _] => ["leading", "flattening", "divergence"].contains(&n.as_str()),
        _ => false,
    };
    if !valid {
        usage();
    }

    // Load OCEL (format inferred from file extension)
    let locel = SlimLinkedOCEL::import_from_path(path).unwrap_or_else(|e| {
        eprintln!("error: could not load '{path}': {e}");
        std::process::exit(1);
    });

    println!("Loaded: {path}");
    println!("  Events:  {}", locel.get_num_evs());
    println!("  Objects: {}", locel.get_num_obs());
    println!();

    // Extract process executions with the chosen case notion
    let executions_start = Instant::now();
    let executions = match notion {
        [] => extract_by_connected_components(&locel),
        [n] if n == "cc" => extract_by_connected_components(&locel),
        [n, t] if n == "leading" => extract_by_leading_type(&locel, t),
        [n, t] if n == "flattening" => extract_by_flattening(&locel, t),
        [n, t] if n == "divergence" => extract_by_divergence(&locel, t),
        [n] if n == "divergence" => {
            let Some((start_type, _, executions)) = extract_by_divergence_best(&locel) else {
                eprintln!("error: the log has no object types");
                std::process::exit(1);
            };
            println!("Best start type: {start_type}\n");
            executions
        }
        _ => unreachable!("validated above"),
    };
    let executions_dur = executions_start.elapsed();
    println!("Executions: {}", executions.len());
    println!("\tin.. {executions_dur:#?}");
    print_quality(&quality(&executions, &locel));
    println!();

    if no_variants {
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
