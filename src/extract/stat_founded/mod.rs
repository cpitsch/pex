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
//!    rejected classes are cut. An object of the class that links every object of a row type
//!    adds the same dependence to all its pairs, which cancels out of comparisons: it does not
//!    count as a link between them, and the row type is tested on the other objects only. If
//!    there are none, the row type abstains; a class for which every row type abstains is cut
//!    without a test.
//!
//! Optionally, redundant E2O classes are dropped as connections first (see [`preprocess`]):
//! their relationships connect nothing, so neither reference units nor executions use them, but
//! traces and the objects of executions still come from all relationships.

mod classes;
mod equivalence;
mod preprocess;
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
pub use preprocess::DroppedClass;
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
    /// Only objects in a single reference unit are rows; objects spanning several units link
    /// units rather than being one
    pub single_unit_rows: bool,
    /// Drop the E2O classes that recorded O2O relationships recompute from a structural class,
    /// as connections (see [`preprocess`])
    pub drop_implied: bool,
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
            single_unit_rows: false,
            drop_implied: false,
        }
    }
}

/// How a class was decided
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Every pair it links shares an event: kept without a test
    Structural,
    /// Not structural, but some row type that does not abstain has no testable result (no test
    /// pairs, no baseline pairs, too few linking objects or `T_0 = 0`): kept without a test and
    /// left out of Holm's procedure, since it could not be cut anyway
    Untestable,
    /// Tested, effect not shown to be negligible: kept
    Kept,
    /// Tested, effect shown to be negligible: cut
    Cut,
    /// Not structural, and every type it links abstains (see [`TestResult::implied`]): every pair
    /// of objects of the same type that the class links is linked through a universal object
    /// only. The class adds the same dependence to every pair it links, which cancels out of
    /// comparisons. Cut without a test and left out of Holm's procedure.
    Context,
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
    /// The E2O classes that were dropped as connections before testing
    pub dropped: Vec<DroppedClass>,
}

/// Extract statistically founded process executions from `locel` (see the module docs)
pub fn extract_by_statistical_test(locel: &SlimLinkedOCEL, cfg: &Config) -> StatFounded {
    // Observations (which events an object takes part in) come from all relationships
    let events_of: Vec<Vec<EventIndex>> = locel
        .get_all_obs()
        .map(|ob| ob.get_e2o_rev(locel).copied().collect())
        .collect();
    // Connections come from the classes, without the redundant ones if asked: the relationships
    // of a dropped class connect nothing
    let all = ConnectionClasses::of(locel);
    let (classes, nbs, dropped) = if cfg.drop_implied {
        let nbs = neighborhoods(locel, &all);
        let structural: Vec<bool> = nbs.iter().map(|n| is_structural(n, &events_of)).collect();
        let (removed, dropped) = preprocess::redundant(locel, &all, &structural);
        let classes = all.without(&removed);
        let nbs = neighborhoods(locel, &classes);
        (classes, nbs, dropped)
    } else {
        let nbs = neighborhoods(locel, &all);
        (all, nbs, Vec::new())
    };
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
    // Rows: objects with a unit (with `single_unit_rows`, exactly one). `universal[c]`: the
    // (neighborhood, type τ) where the neighborhood holds every row of type τ. `implied[c][τ]`: some neighborhood of `c` is universal for τ, and every
    // other one holds fewer than two objects of τ, so that nothing is left to test.
    let n_types = locel.get_ob_types().count();
    let type_of = |x: ObjectIndex| x.get_ob(locel).object_type;
    let is_row: Vec<bool> = units_of
        .iter()
        .map(|u| !u.is_empty() && (!cfg.single_unit_rows || u.len() == 1))
        .collect();
    let mut n_rows = vec![0; n_types];
    for ob in locel.get_all_obs().filter(|&ob| is_row[ix(ob)]) {
        n_rows[type_of(ob)] += 1;
    }
    let mut universal: Vec<Vec<(usize, usize)>> = vec![Vec::new(); classes.len()];
    let mut implied = vec![vec![false; n_types]; classes.len()];
    // `linked_otherwise[c]`: some neighborhood of `c` that is not universal for a type τ holds
    // two objects of τ, rows or not. Then `c` links objects that the universal ones do not
    // account for, and it cannot be a context class.
    let mut linked_otherwise = vec![false; classes.len()];
    for (c, nbs) in nbs.iter().enumerate() {
        if structural[c] {
            continue;
        }
        let mut rest = vec![false; n_types];
        for (k, nb) in nbs.iter().enumerate() {
            let mut count = vec![0; n_types];
            let mut count_all = vec![0; n_types];
            for &x in &nb.members {
                count_all[type_of(x)] += 1;
                if is_row[ix(x)] {
                    count[type_of(x)] += 1;
                }
            }
            for t in 0..n_types {
                if n_rows[t] >= 2 && count[t] == n_rows[t] {
                    universal[c].push((k, t));
                } else {
                    if count[t] >= 2 {
                        rest[t] = true;
                    }
                    if count_all[t] >= 2 {
                        linked_otherwise[c] = true;
                    }
                }
            }
        }
        for t in 0..n_types {
            implied[c][t] = !rest[t] && universal[c].iter().any(|&(_, u)| u == t);
        }
    }

    // A universal neighborhood links all pairs of its type alike, so it does not count as a link
    // between them: that would leave no baseline pairs for the other classes
    let mut links: Vec<Vec<(u32, u32)>> = vec![Vec::new(); locel.get_num_obs()];
    for (c, nbs) in nbs.iter().enumerate() {
        if structural[c] {
            continue;
        }
        for (k, nb) in nbs.iter().enumerate() {
            for &x in &nb.members {
                if !universal[c].contains(&(k, type_of(x))) {
                    links[ix(x)].push((c as u32, nb.center.into_inner()));
                }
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
        is_row: &is_row,
        n_rows: &n_rows,
        universal: &universal,
        implied: &implied,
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

    // Intersection-union: the largest p-value over the row types that do not abstain, only if
    // all of them were tested
    let mut p_values = vec![None; classes.len()];
    let mut context = vec![false; classes.len()];
    for class_results in results.chunk_by(|a, b| a.class == b.class) {
        let c = class_results[0].class;
        let voting: Vec<&TestResult> = class_results.iter().filter(|r| !r.implied).collect();
        if voting.is_empty() && !linked_otherwise[c] {
            context[c] = true;
        } else if voting.iter().all(|r| r.testable) {
            p_values[c] = voting.iter().map(|r| r.p_value).reduce(f64::max);
        }
    }

    // Holm's procedure over the tested classes only
    let cut = holm(&p_values, cfg.alpha);
    let decisions: Vec<Decision> = (0..classes.len())
        .map(|c| match (structural[c], p_values[c], cut[c]) {
            (true, _, _) => Decision::Structural,
            (false, None, _) if context[c] => Decision::Context,
            (false, None, _) => Decision::Untestable,
            (false, Some(_), true) => Decision::Cut,
            (false, Some(_), false) => Decision::Kept,
        })
        .collect();
    let kept: Vec<bool> = (0..classes.len()).map(|c| !cut[c] && !context[c]).collect();
    let (executions, _) = components(locel, &classes, &kept);

    let joins = |c: usize| matches!(decisions[c], Decision::Untestable | Decision::Kept);
    let mut joining_objects: Vec<ObjectIndex> = Vec::new();
    for ev in locel.get_all_evs() {
        let data = ev.get_ev(locel);
        for &(q, ob) in &data.relationships {
            let ty = ob.get_ob(locel).object_type;
            if classes
                .of_e2o(data.event_type, q.into_inner() as usize, ty)
                .is_some_and(joins)
            {
                joining_objects.push(ob);
            }
        }
    }
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            let ty = target.get_ob(locel).object_type;
            if classes
                .of_o2o(data.object_type, q.into_inner() as usize, ty)
                .is_some_and(joins)
            {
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
        dropped,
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
/// Definition "Process Execution Extraction"): per connected component with an event, its events
/// and objects, and every object that any relationship of the log relates to one of them (E2O
/// from its events, O2O in either direction from its objects). Relationships whose class is not
/// one of `classes` connect nothing. Also returns the execution of every event (`NO_UNIT`
/// for events without objects, which are dropped). Executions are numbered by their first event.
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
            let class = classes.of_e2o(data.event_type, q.into_inner() as usize, ty);
            if class.is_some_and(|c| keep[c]) {
                uf.union(ev_node(ev), ix(ob));
            }
        }
    }
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            let ty = target.get_ob(locel).object_type;
            let class = classes.of_o2o(data.object_type, q.into_inner() as usize, ty);
            if class.is_some_and(|c| keep[c]) {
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
    let execution_of_object: Vec<u32> = (0..n_obs).map(|i| execution_of_root[uf.find(i)]).collect();
    for ob in locel.get_all_obs() {
        let e = execution_of_object[ix(ob)];
        if e != NO_UNIT {
            parts[e as usize].0.push(ob);
        }
        for &(_, target) in &ob.get_ob(locel).relationships {
            if e != NO_UNIT {
                parts[e as usize].0.push(target);
            }
            let f = execution_of_object[ix(target)];
            if f != NO_UNIT {
                parts[f as usize].0.push(ob);
            }
        }
    }
    let executions = parts
        .into_iter()
        .map(|(objects, events)| ProcessExecution::new(objects, events))
        .collect();
    (executions, execution_of_event)
}
