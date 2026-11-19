//! Statistically founded process executions: the connected components of the log graph after
//! cutting every class of relationships whose added dependence is shown to be negligible.
//! Follows `method_jackknife.typ` of the research notes.
//!
//! 1. Connection classes: E2O `(activity, qualifier, object type)` and O2O
//!    `(source type, qualifier, target type)`.
//! 2. Structural dependencies: classes whose linked objects all share an event. They are kept
//!    untested; the components of the log graph without all other classes are the reference
//!    units.
//! 3. Every other class is tested once per row type: are linked rows without a common unit at
//!    most negligibly more alike (in their control flow) than unlinked rows without a common unit
//!    of the same strata? One-sided equivalence test against the margin
//!    `δ = (κ - 1) / (m̄ - 1)`, jackknife standard error over the linking objects, Student's t.
//! 4. A class's p-value is the largest over its row types; Holm's procedure across classes; the
//!    rejected classes are cut.

mod classes;
mod equivalence;
mod student_t;
#[cfg(test)]
mod tests;
mod traces;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

pub use classes::ConnectionClass;
pub use equivalence::TestResult;
pub use student_t::student_t_cdf;

use rayon::prelude::*;

use super::connected_components::UnionFind;
use crate::execution::ProcessExecution;
use classes::{ConnectionClasses, is_structural, ix, neighborhoods};
use equivalence::{Context, row_types, test_class};
use traces::Traces;

/// Parameters of [`extract_by_statistical_test`]
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Level of Holm's procedure: bound on the probability of cutting any class whose effect
    /// reaches its margin
    pub alpha: f64,
    /// Tolerated variance inflation, giving the margin `δ = (κ - 1) / (m̄ - 1)`
    pub kappa: f64,
    /// A fixed margin instead of the one from `kappa`
    pub delta: Option<f64>,
    /// Fewest linking objects for a testable result
    pub min_groups: usize,
    /// Pairs of one neighborhood beyond which test pairs are sampled
    pub max_pairs_per_neighborhood: usize,
    /// Pairs of one pair of strata beyond which baseline pairs are sampled
    pub max_baseline_pairs_per_cell: usize,
    /// Seed for the sampling
    pub seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            alpha: 0.05,
            kappa: 1.1,
            delta: None,
            min_groups: 5,
            max_pairs_per_neighborhood: 10_000,
            max_baseline_pairs_per_cell: 10_000,
            seed: 0,
        }
    }
}

/// How a class was decided
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Every pair it links shares an event: kept without a test
    Structural,
    /// Not structural, but some row type has no testable result (no test pairs, no baseline
    /// pairs, too few linking objects or `T_0 = 0`): kept without a test and left out of Holm's
    /// procedure, since it could not be cut anyway
    Untestable,
    /// Tested, effect not shown to be negligible: kept
    Kept,
    /// Tested, effect shown to be negligible: cut
    Cut,
}

/// The result of [`extract_by_statistical_test`]
#[derive(Debug, Clone)]
pub struct StatFounded {
    /// The connection classes of the log, sorted
    pub classes: Vec<ConnectionClass>,
    /// The decision per class, indexed like `classes`
    pub decisions: Vec<Decision>,
    /// `p_c` per class: the largest p-value over its row types; `None` for structural and
    /// untestable classes
    pub p_values: Vec<Option<f64>>,
    /// One result per tested class and row type with test pairs
    pub results: Vec<TestResult>,
    /// The connected components of the log graph without the tested classes
    pub reference_units: Vec<ProcessExecution>,
    /// The connected components of the log graph without the cut classes
    pub executions: Vec<ProcessExecution>,
    /// Objects with a relationship of a tested class that was kept: the objects that join
    /// reference units into executions
    pub joining_objects: Vec<ObjectIndex>,
}

/// Extract statistically founded process executions from `locel` (see the module docs)
pub fn extract_by_statistical_test(locel: &SlimLinkedOCEL, cfg: &Config) -> StatFounded {
    let classes = ConnectionClasses::of(locel);
    let nbs = neighborhoods(locel, &classes);
    let events_of: Vec<Vec<EventIndex>> = locel
        .get_all_obs()
        .map(|ob| ob.get_e2o_rev(locel).copied().collect())
        .collect();
    let structural: Vec<bool> = nbs.iter().map(|n| is_structural(n, &events_of)).collect();

    let (reference_units, unit_of_event) = components(locel, &classes, &structural);
    let units_of: Vec<Vec<u32>> = events_of
        .iter()
        .map(|evs| {
            let mut units: Vec<u32> = evs
                .iter()
                .map(|&ev| unit_of_event[ev.into_inner() as usize])
                .filter(|&u| u != NO_UNIT)
                .collect();
            units.sort_unstable();
            units.dedup();
            units
        })
        .collect();
    let mut links: Vec<Vec<(u32, u32)>> = vec![Vec::new(); locel.get_num_obs()];
    for (c, nbs) in nbs.iter().enumerate() {
        if structural[c] {
            continue;
        }
        for nb in nbs {
            for &x in &nb.members {
                links[ix(x)].push((c as u32, nb.center.into_inner()));
            }
        }
    }
    for l in &mut links {
        l.sort_unstable();
    }

    let ctx = Context {
        locel,
        cfg,
        units_of: &units_of,
        links: &links,
    };
    // One test per tested class and row type, in parallel. Each test seeds its own sampling, so
    // the results do not depend on the scheduling; each worker memoizes its own distances.
    let traces = Traces::of(locel);
    let tests: Vec<(usize, usize)> = (0..classes.len())
        .filter(|&c| !structural[c])
        .flat_map(|c| row_types(&ctx, &nbs[c]).into_iter().map(move |t| (c, t)))
        .collect();
    let results: Vec<TestResult> = tests
        .par_iter()
        .map_init(
            || traces.distances(),
            |dist, &(c, t)| test_class(&ctx, dist, c, t, &nbs[c]),
        )
        .flatten_iter()
        .collect();

    // Intersection-union: the largest p-value over the row types, only if all of them were
    // tested
    let mut p_values = vec![None; classes.len()];
    for class_results in results.chunk_by(|a, b| a.class == b.class) {
        if class_results.iter().all(|r| r.testable) {
            let c = class_results[0].class;
            p_values[c] = class_results.iter().map(|r| r.p_value).reduce(f64::max);
        }
    }

    // Holm's procedure over the tested classes only
    let cut = holm(&p_values, cfg.alpha);
    let decisions: Vec<Decision> = (0..classes.len())
        .map(|c| match (structural[c], p_values[c], cut[c]) {
            (true, _, _) => Decision::Structural,
            (false, None, _) => Decision::Untestable,
            (false, Some(_), true) => Decision::Cut,
            (false, Some(_), false) => Decision::Kept,
        })
        .collect();
    let kept: Vec<bool> = cut.iter().map(|&cut| !cut).collect();
    let (executions, _) = components(locel, &classes, &kept);

    let joins = |c: usize| matches!(decisions[c], Decision::Untestable | Decision::Kept);
    let mut joining_objects: Vec<ObjectIndex> = Vec::new();
    for ev in locel.get_all_evs() {
        let data = ev.get_ev(locel);
        for &(q, ob) in &data.relationships {
            let ty = ob.get_ob(locel).object_type;
            if joins(classes.of_e2o(data.event_type, q.into_inner() as usize, ty)) {
                joining_objects.push(ob);
            }
        }
    }
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            let ty = target.get_ob(locel).object_type;
            if joins(classes.of_o2o(data.object_type, q.into_inner() as usize, ty)) {
                joining_objects.extend([ob, target]);
            }
        }
    }
    joining_objects.sort_unstable();
    joining_objects.dedup();

    StatFounded {
        classes: classes.classes,
        decisions,
        p_values,
        results,
        reference_units,
        executions,
        joining_objects,
    }
}

/// Holm's step-down procedure over the classes with a p-value: which are rejected
fn holm(p_values: &[Option<f64>], alpha: f64) -> Vec<bool> {
    let mut order: Vec<(usize, f64)> = p_values
        .iter()
        .enumerate()
        .filter_map(|(c, p)| p.map(|p| (c, p)))
        .collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1));
    let m = order.len();
    let mut rejected = vec![false; p_values.len()];
    for (i, &(c, p)) in order.iter().enumerate() {
        if p > alpha / (m - i) as f64 {
            break;
        }
        rejected[c] = true;
    }
    rejected
}

const NO_UNIT: u32 = u32::MAX;

/// The executions of the log graph restricted to the classes with `keep[c]` (method,
/// Definition "Connected-Component Executions"): per connected component with an event, its
/// events and all their objects. Also returns the execution of every event (`NO_UNIT` for
/// events without objects, which are dropped). Executions are numbered by their first event.
fn components(
    locel: &SlimLinkedOCEL,
    classes: &ConnectionClasses,
    keep: &[bool],
) -> (Vec<ProcessExecution>, Vec<u32>) {
    let n_obs = locel.get_num_obs();
    let ev_node = |ev: EventIndex| n_obs + ev.into_inner() as usize;
    let mut uf = UnionFind::new(n_obs + locel.get_num_evs());
    for ev in locel.get_all_evs() {
        let data = ev.get_ev(locel);
        for &(q, ob) in &data.relationships {
            let ty = ob.get_ob(locel).object_type;
            if keep[classes.of_e2o(data.event_type, q.into_inner() as usize, ty)] {
                uf.union(ev_node(ev), ix(ob));
            }
        }
    }
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            let ty = target.get_ob(locel).object_type;
            if keep[classes.of_o2o(data.object_type, q.into_inner() as usize, ty)] {
                uf.union(ix(ob), ix(target));
            }
        }
    }

    let mut execution_of_root = vec![NO_UNIT; n_obs + locel.get_num_evs()];
    let mut execution_of_event = vec![NO_UNIT; locel.get_num_evs()];
    let mut parts: Vec<(Vec<ObjectIndex>, Vec<EventIndex>)> = Vec::new();
    for ev in locel.get_all_evs() {
        if ev.get_e2o(locel).next().is_none() {
            continue;
        }
        let root = uf.find(ev_node(ev));
        if execution_of_root[root] == NO_UNIT {
            execution_of_root[root] = parts.len() as u32;
            parts.push((Vec::new(), Vec::new()));
        }
        let e = execution_of_root[root];
        execution_of_event[ev.into_inner() as usize] = e;
        let (objects, events) = &mut parts[e as usize];
        events.push(ev);
        objects.extend(ev.get_e2o(locel).copied());
    }
    let executions = parts
        .into_iter()
        .map(|(objects, events)| ProcessExecution::new(objects, events))
        .collect();
    (executions, execution_of_event)
}
