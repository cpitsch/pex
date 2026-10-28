use std::time::Instant;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use pex::{compute_variants, extract_by_connected_components, extract_by_leading_type};
use process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::SlimLinkedOCEL;
use process_mining::core::io::Importable;

mod support;

const REAL_LOG_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/benches/data/order-management.xml.gz"
);

fn real_data_benches(c: &mut Criterion) {
    let locel = SlimLinkedOCEL::import_from_path(REAL_LOG_PATH).unwrap_or_else(|e| {
        panic!(
            "failed to load {REAL_LOG_PATH}: {e}\n\
             this fixture is gitignored (see .gitignore) — copy it into benches/data/ manually"
        )
    });

    // The whole log is one connected component, so this is cheap and safe for criterion's
    // normal statistical sampling.
    let mut group = c.benchmark_group("order-management (real)");
    group.bench_function("extract_by_connected_components", |b| {
        b.iter(|| extract_by_connected_components(&locel))
    });
    let cc_execs = extract_by_connected_components(&locel);
    group.bench_function("compute_variants(connected_components)", |b| {
        b.iter(|| compute_variants(&cc_execs, &locel))
    });
    group.finish();

    // Leading-type extraction on this log produces ~2000 executions that are all pairwise
    // non-isomorphic, so compute_variants hits its worst case: every one of the ~2000^2/2
    // comparisons runs the full isomorphism check with none short-circuiting. A single call
    // already takes minutes; criterion's >=10-sample minimum would multiply that into tens
    // of minutes, so these are timed once by hand instead of looped through `b.iter`.
    println!("\norder-management (real): single-shot timings (not criterion-sampled)");

    let start = Instant::now();
    let lt_execs = extract_by_leading_type(&locel, "orders");
    println!(
        "  extract_by_leading_type(orders): {:?} ({} executions)",
        start.elapsed(),
        lt_execs.len()
    );

    let start = Instant::now();
    let variants = compute_variants(&lt_execs, &locel);
    println!(
        "  compute_variants(leading_type):  {:?} ({} variants)",
        start.elapsed(),
        variants.len()
    );
}

fn synthetic_disjoint_benches(c: &mut Criterion) {
    let mut group = c.benchmark_group("synthetic disjoint cases");
    group.sample_size(10);
    for n_cases in [50usize, 200, 800] {
        let locel = SlimLinkedOCEL::from_ocel(support::build(n_cases, 3, false));
        let execs = extract_by_connected_components(&locel);

        group.bench_with_input(
            BenchmarkId::new("connected_components", n_cases),
            &locel,
            |b, locel| b.iter(|| extract_by_connected_components(locel)),
        );
        group.bench_with_input(
            BenchmarkId::new("leading_type", n_cases),
            &locel,
            |b, locel| b.iter(|| extract_by_leading_type(locel, "order")),
        );
        group.bench_with_input(
            BenchmarkId::new("compute_variants", n_cases),
            &(&locel, &execs),
            |b, (locel, execs)| b.iter(|| compute_variants(execs, locel)),
        );
    }
    group.finish();
}

/// Every event also touches one object shared across all cases, so connected-components
/// extraction collapses the whole log into a single execution — the degenerate case
/// leading-type extraction exists to avoid. Compares the two strategies under that stress.
fn synthetic_shared_resource_benches(c: &mut Criterion) {
    let mut group = c.benchmark_group("synthetic shared-resource (CC worst case)");
    group.sample_size(10);
    for n_cases in [50usize, 200, 800] {
        let locel = SlimLinkedOCEL::from_ocel(support::build(n_cases, 3, true));

        group.bench_with_input(
            BenchmarkId::new("connected_components", n_cases),
            &locel,
            |b, locel| b.iter(|| extract_by_connected_components(locel)),
        );
        group.bench_with_input(
            BenchmarkId::new("leading_type", n_cases),
            &locel,
            |b, locel| b.iter(|| extract_by_leading_type(locel, "order")),
        );
    }
    group.finish();
}

criterion_group!(
    benches,
    real_data_benches,
    synthetic_disjoint_benches,
    synthetic_shared_resource_benches
);
criterion_main!(benches);
