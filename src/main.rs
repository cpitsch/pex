use std::time::Instant;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
};
use process_mining::core::io::Importable;

use pex::{compute_variants, extract_by_connected_components};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        eprintln!("Usage: pex <path>");
        eprintln!();
        eprintln!("  <path>  Path to an OCEL file (.xml, .json, .ocel.json)");
        std::process::exit(1);
    }
    let path = &args[1];

    // Load OCEL (format inferred from file extension)
    let locel = SlimLinkedOCEL::import_from_path(path).unwrap_or_else(|e| {
        eprintln!("error: could not load '{path}': {e}");
        std::process::exit(1);
    });

    println!("Loaded: {path}");
    println!("  Events:  {}", locel.get_num_evs());
    println!("  Objects: {}", locel.get_num_obs());
    println!();

    // Extract process executions via connected components
    let executions_start = Instant::now();
    let executions = extract_by_connected_components(&locel);
    let executions_dur = executions_start.elapsed();
    println!("Executions: {}", executions.len());
    println!("\tin.. {executions_dur:#?}\n");

    // Group into variants, sorted by frequency descending
    let variants_start = Instant::now();
    let mut variants = compute_variants(&executions, &locel);
    variants.sort_by_key(|v| std::cmp::Reverse(v.executions.len()));
    let variants_dur = variants_start.elapsed();
    println!("Variants: {}", variants.len());
    println!("\tin.. {variants_dur:#?}");
}
