//! One row per order of order management for the type I error experiment in
//! `experiments/type_1_error/`: its packages (through O2O, as `;`-separated indices), whether
//! it has a failed delivery, and the execution containing it under leading type (leading type
//! orders), stat (delta 0.2, both flags) and the advanced notion (start type customers).
//!
//! Usage: cargo run --release --example type_1_error_rate_prep -- <order management log> <out.csv>

use std::collections::HashSet;
use std::fmt::Write as _;

use pex::extract::stat_founded::{self, extract_by_statistical_test};
use pex::{ProcessExecution, extract_by_divergence, extract_by_leading_type};
use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{ObjectIndex, SlimLinkedOCEL},
};
use process_mining::core::io::Importable;

/// The executions containing each object
fn execution_of(n_obs: usize, executions: &[ProcessExecution]) -> Vec<Vec<usize>> {
    let mut of = vec![Vec::new(); n_obs];
    for (i, ex) in executions.iter().enumerate() {
        for ob in ex.objects() {
            of[ob.into_inner() as usize].push(i);
        }
    }
    of
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("log");
    let out = args.next().expect("out.csv");
    let locel = SlimLinkedOCEL::import_from_path(&path).expect("import");
    let types: Vec<&str> = locel.get_ob_types().collect();
    let acts: Vec<&str> = locel.get_ev_types().collect();
    let ty = |o: ObjectIndex| types[o.get_ob(&locel).object_type];
    let n = locel.get_num_obs();

    // O2O in both directions
    let mut o2o: Vec<Vec<ObjectIndex>> = vec![Vec::new(); n];
    for ob in locel.get_all_obs() {
        for &(_, target) in &ob.get_ob(&locel).relationships {
            o2o[ob.into_inner() as usize].push(target);
            o2o[target.into_inner() as usize].push(ob);
        }
    }
    let linked = |o: ObjectIndex, t: &str| -> Vec<ObjectIndex> {
        let mut v: Vec<ObjectIndex> = o2o[o.into_inner() as usize]
            .iter()
            .copied()
            .filter(|&x| ty(x) == t)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };

    let cfg = stat_founded::Config {
        delta: Some(0.2),
        single_unit_rows: true,
        drop_implied: true,
        ..Default::default()
    };
    let leading = extract_by_leading_type(&locel, "orders");
    let stat = extract_by_statistical_test(&locel, &cfg).executions;
    let adv = extract_by_divergence(&locel, "customers");
    let leading_of = execution_of(n, &leading);
    let stat_of = execution_of(n, &stat);
    let adv_of = execution_of(n, &adv);
    eprintln!(
        "leading type {} executions, stat {}, advanced {}",
        leading.len(),
        stat.len(),
        adv.len()
    );

    let mut csv = String::from("order,packages,leading,stat,advanced,failed\n");
    let mut multi = 0;
    for order in locel.get_all_obs().filter(|&o| ty(o) == "orders") {
        let items = linked(order, "items");
        let mut packages: Vec<ObjectIndex> =
            items.iter().flat_map(|&i| linked(i, "packages")).collect();
        packages.sort_unstable();
        packages.dedup();
        let packages: Vec<String> = packages
            .iter()
            .map(|p| p.into_inner().to_string())
            .collect();

        // Events of the order and its items
        let mut evs = HashSet::new();
        for &o in std::iter::once(&order).chain(&items) {
            evs.extend(o.get_e2o_rev(&locel).copied());
        }
        let failed = evs
            .iter()
            .any(|&e| acts[e.get_ev(&locel).event_type] == "failed delivery");

        let mut one = |of: &[Vec<usize>]| {
            let v = &of[order.into_inner() as usize];
            if v.len() != 1 {
                multi += 1;
            }
            v.first().map_or(String::new(), |x| x.to_string())
        };
        let (l, s, a) = (one(&leading_of), one(&stat_of), one(&adv_of));
        writeln!(
            csv,
            "{},{},{l},{s},{a},{}",
            order.into_inner(),
            packages.join(";"),
            failed as u8
        )
        .unwrap();
    }
    eprintln!("orders not in exactly one execution (per notion): {multi}");
    std::fs::write(&out, csv).unwrap();
}
