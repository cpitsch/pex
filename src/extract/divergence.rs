//! Extraction by divergence, the advanced case notion of van Detten et al., "A
//! Framework for Advanced Case Notions in Object-Centric Process Mining" (ICPM
//! 2024 Workshops).
//!
//! One execution per object of the start type: a level-wise BFS over the log
//! graph that adds objects whose type diverges on the reaching event's activity
//! as leaves, without expanding them. Also the paper's quality measures, used
//! to pick the best start type, and connected components of the pruned graph.

use std::collections::HashMap;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

use super::connected_components::UnionFind;
use crate::execution::ProcessExecution;

/// The objects of each event, sorted and deduplicated, indexed by event. These are the E2O edges
/// of the log graph as a set, ignoring qualifiers.
fn event_objects(locel: &SlimLinkedOCEL) -> Vec<Vec<ObjectIndex>> {
    locel
        .get_all_evs()
        .map(|ev| {
            let mut obs: Vec<ObjectIndex> = ev.get_e2o(locel).copied().collect();
            obs.sort_unstable();
            obs.dedup();
            obs
        })
        .collect()
}

/// The paper's `div`: for each activity, the object types that diverge on it. Type `ot` diverges
/// on activity `a` if two `a`-events with different object sets share an object of type `ot`.
struct DivergingTypes {
    n_ob_types: usize,
    table: Vec<bool>,
}

impl DivergingTypes {
    fn compute(locel: &SlimLinkedOCEL) -> Self {
        let ev_ix = |ev: EventIndex| ev.into_inner() as usize;
        let n_ob_types = locel.get_ob_types().count();
        let mut table = vec![false; locel.get_ev_types().count() * n_ob_types];

        // Sorted and deduplicated, so object sets compare as Vecs
        let ev_obs = event_objects(locel);

        // Per object, compare each event's object set with that of the object's first event of
        // the same activity
        let mut first_of_activity: HashMap<usize, EventIndex> = HashMap::new();
        for ob in locel.get_all_obs() {
            let ob_type = ob.get_ob(locel).object_type;
            first_of_activity.clear();
            for &ev in ob.get_e2o_rev(locel) {
                let activity = ev.get_ev(locel).event_type;
                let first = *first_of_activity.entry(activity).or_insert(ev);
                if ev_obs[ev_ix(first)] != ev_obs[ev_ix(ev)] {
                    table[activity * n_ob_types + ob_type] = true;
                }
            }
        }

        Self { n_ob_types, table }
    }

    fn contains(&self, activity: usize, ob_type: usize) -> bool {
        self.table[activity * self.n_ob_types + ob_type]
    }
}

/// Extract one process execution per object of `start_type`, following Algorithm 1 of van
/// Detten et al.
///
/// Starting from the object, each level adds the new events of the objects added in the previous
/// level. Their objects are then added: those whose type diverges on the event's activity as
/// leaves, which are not expanded, and all others to be expanded in the next level. Other objects
/// of the start type are never added.
pub fn extract_by_divergence(locel: &SlimLinkedOCEL, start_type: &str) -> Vec<ProcessExecution> {
    let Some(start_type_ix) = locel.get_ob_types().position(|ot| ot == start_type) else {
        return Vec::new();
    };
    let div = DivergingTypes::compute(locel);
    let ob_ix = |ob: ObjectIndex| ob.into_inner() as usize;
    let ev_ix = |ev: EventIndex| ev.into_inner() as usize;
    let ob_type = |ob: ObjectIndex| ob.get_ob(locel).object_type;
    // Shared across seeds and reset only at the entries a seed added, as in leading_type.rs
    let mut ob_seen = vec![false; locel.get_num_obs()];
    let mut ev_seen = vec![false; locel.get_num_evs()];

    locel
        .get_obs_of_type(start_type)
        .map(|&seed| {
            let mut objects = vec![seed];
            let mut events: Vec<EventIndex> = Vec::new();
            ob_seen[ob_ix(seed)] = true;
            // O'' of Algorithm 1: the objects to expand in the current level
            let mut frontier = vec![seed];

            while !frontier.is_empty() {
                // E'': events of the frontier not yet in the case
                let level_start = events.len();
                for &o in &frontier {
                    for &ev in o.get_e2o_rev(locel) {
                        if !ev_seen[ev_ix(ev)] {
                            ev_seen[ev_ix(ev)] = true;
                            events.push(ev);
                        }
                    }
                }
                let new_events = &events[level_start..];

                // Next O'': objects not diverging on the activity of an event that reaches them
                frontier.clear();
                for &ev in new_events {
                    let activity = ev.get_ev(locel).event_type;
                    for &ob in ev.get_e2o(locel) {
                        let t = ob_type(ob);
                        if !ob_seen[ob_ix(ob)] && t != start_type_ix && !div.contains(activity, t) {
                            ob_seen[ob_ix(ob)] = true;
                            objects.push(ob);
                            frontier.push(ob);
                        }
                    }
                }

                // O''': the remaining objects are leaves. Added after O'', so an object reached
                // both ways in the same level is expanded.
                for &ev in new_events {
                    for &ob in ev.get_e2o(locel) {
                        if !ob_seen[ob_ix(ob)] && ob_type(ob) != start_type_ix {
                            ob_seen[ob_ix(ob)] = true;
                            objects.push(ob);
                        }
                    }
                }
            }

            for &ob in &objects {
                ob_seen[ob_ix(ob)] = false;
            }
            for &ev in &events {
                ev_seen[ev_ix(ev)] = false;
            }

            ProcessExecution::new(objects, events)
        })
        .collect()
}

/// Extract one process execution per connected component of the log graph without the E2O edges
/// whose object type diverges on the event's activity. Not part of van Detten et al.
///
/// The objects of pruned edges are added to their event's execution as leaves: they are part of
/// it, but their other events are not. Components without events, and events without objects,
/// are dropped.
pub fn extract_by_pruned_components(locel: &SlimLinkedOCEL) -> Vec<ProcessExecution> {
    let div = DivergingTypes::compute(locel);
    // Union-find over objects and events, events after objects
    let n_obs = locel.get_num_obs();
    let ob_node = |ob: ObjectIndex| ob.into_inner() as usize;
    let ev_node = |ev: EventIndex| n_obs + ev.into_inner() as usize;
    let mut uf = UnionFind::new(n_obs + locel.get_num_evs());
    for ev in locel.get_all_evs() {
        let activity = ev.get_ev(locel).event_type;
        for &ob in ev.get_e2o(locel) {
            if !div.contains(activity, ob.get_ob(locel).object_type) {
                uf.union(ev_node(ev), ob_node(ob));
            }
        }
    }

    // All objects of a component's events join it: those linked by a kept edge are its members
    // anyway, the others are leaves
    let mut component_of_root = vec![usize::MAX; n_obs + locel.get_num_evs()];
    let mut components: Vec<(Vec<ObjectIndex>, Vec<EventIndex>)> = Vec::new();
    for ev in locel.get_all_evs() {
        if ev.get_e2o(locel).next().is_none() {
            continue;
        }
        let root = uf.find(ev_node(ev));
        if component_of_root[root] == usize::MAX {
            component_of_root[root] = components.len();
            components.push((Vec::new(), Vec::new()));
        }
        let (objects, events) = &mut components[component_of_root[root]];
        events.push(ev);
        objects.extend(ev.get_e2o(locel).copied());
    }
    components
        .into_iter()
        .map(|(objects, events)| ProcessExecution::new(objects, events))
        .collect()
}

/// Run [`extract_by_divergence`] for every object type and return the start type whose
/// executions have the highest total [`quality`], with that quality and those executions, as van
/// Detten et al. propose. Ties go to the first type; `None` if the log has no object types.
pub fn extract_by_divergence_best(
    locel: &SlimLinkedOCEL,
) -> Option<(&str, Quality, Vec<ProcessExecution>)> {
    best_by_quality(locel, extract_by_divergence)
}

/// Run `extract` for every object type and return the type whose executions have the highest
/// total [`quality`], with that quality and those executions. Ties go to the first type; `None`
/// if the log has no object types.
pub(crate) fn best_by_quality(
    locel: &SlimLinkedOCEL,
    extract: impl Fn(&SlimLinkedOCEL, &str) -> Vec<ProcessExecution>,
) -> Option<(&str, Quality, Vec<ProcessExecution>)> {
    let mut best: Option<(&str, Quality, Vec<ProcessExecution>)> = None;
    for ob_type in locel.get_ob_types() {
        let execs = extract(locel, ob_type);
        let q = quality(&execs, locel);
        if best
            .as_ref()
            .is_none_or(|(_, best_q, _)| q.total > best_q.total)
        {
            best = Some((ob_type, q, execs));
        }
    }
    best
}

/// Quality of a set of process executions with respect to the log they were extracted from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quality {
    /// Share of objects that appear in exactly one execution
    pub objects: f64,
    /// Share of events that appear in exactly one execution
    pub events: f64,
    /// Share of E2O edges that appear in exactly one execution. An execution contains an edge if
    /// it contains both its event and its object.
    pub e2o: f64,
    /// Mean of `objects`, `events` and `e2o`
    pub correctness: f64,
    /// `1 - average execution size / log size`, sizes counting events plus objects. 1 if there
    /// are no executions.
    pub simplicity: f64,
    /// Harmonic mean of `correctness` and `simplicity`
    pub total: f64,
}

/// Compute the quality measures of van Detten et al. for `executions`, extracted from `locel`
/// by any case notion.
pub fn quality(executions: &[ProcessExecution], locel: &SlimLinkedOCEL) -> Quality {
    let ev_obs = event_objects(locel);
    // Edge (ev, ev_obs[ev][i]) has id edge_offset[ev] + i
    let mut edge_offset = Vec::with_capacity(ev_obs.len());
    let mut n_edges = 0;
    for obs in &ev_obs {
        edge_offset.push(n_edges);
        n_edges += obs.len();
    }

    let mut ob_count = vec![0u32; locel.get_num_obs()];
    let mut ev_count = vec![0u32; locel.get_num_evs()];
    let mut edge_count = vec![0u32; n_edges];
    // Marks the objects of the current execution, cheaper than `pe.contains_object`
    let mut in_objects = vec![false; locel.get_num_obs()];
    let mut size_sum = 0;
    for pe in executions {
        size_sum += pe.objects().len() + pe.events().len();
        for ob in pe.objects() {
            ob_count[ob.into_inner() as usize] += 1;
            in_objects[ob.into_inner() as usize] = true;
        }
        for ev in pe.events() {
            let ev = ev.into_inner() as usize;
            ev_count[ev] += 1;
            for (i, ob) in ev_obs[ev].iter().enumerate() {
                if in_objects[ob.into_inner() as usize] {
                    edge_count[edge_offset[ev] + i] += 1;
                }
            }
        }
        for ob in pe.objects() {
            in_objects[ob.into_inner() as usize] = false;
        }
    }

    let share_once =
        |counts: &[u32]| counts.iter().filter(|&&c| c == 1).count() as f64 / counts.len() as f64;
    let objects = share_once(&ob_count);
    let events = share_once(&ev_count);
    let e2o = share_once(&edge_count);
    let correctness = (objects + events + e2o) / 3.0;

    let simplicity = if executions.is_empty() {
        1.0
    } else {
        let avg_size = size_sum as f64 / executions.len() as f64;
        1.0 - avg_size / (locel.get_num_evs() + locel.get_num_obs()) as f64
    };
    let total = if correctness + simplicity == 0.0 {
        0.0
    } else {
        2.0 * correctness * simplicity / (correctness + simplicity)
    };

    Quality {
        objects,
        events,
        e2o,
        correctness,
        simplicity,
        total,
    }
}

#[cfg(test)]
mod tests {
    use process_mining::core::chrono;

    use super::*;
    use crate::{
        extract::{extract_by_connected_components, extract_by_flattening},
        fixtures::loan_log,
    };

    fn assert_close(actual: f64, expected: f64, what: &str) {
        // Inclusive, so values like 0.375 match the paper's 0.38
        assert!(
            (actual - expected).abs() <= 0.005 + 1e-9,
            "{what}: {actual} != {expected}"
        );
    }

    /// Assert that the execution containing `obs[0]` has exactly the objects `obs` and the events
    /// `ev:i` for `i` in `evs`.
    fn assert_case(
        locel: &SlimLinkedOCEL,
        execs: &[ProcessExecution],
        obs: &[&str],
        evs: &[usize],
    ) {
        let first = locel.get_ob_by_id(obs[0]).unwrap();
        let exec = execs.iter().find(|ex| ex.contains_object(first)).unwrap();
        let expected = ProcessExecution::new(
            obs.iter()
                .map(|id| locel.get_ob_by_id(id).unwrap())
                .collect(),
            evs.iter()
                .map(|i| locel.get_ev_by_id(format!("ev:{i}")).unwrap())
                .collect(),
        );
        assert_eq!(*exec, expected, "case of {}", obs[0]);
    }

    #[test]
    fn divergence_loan_log() {
        let locel = loan_log();
        let div = DivergingTypes::compute(&locel);
        let mut pairs = Vec::new();
        for (a, activity) in locel.get_ev_types().enumerate() {
            for (t, ob_type) in locel.get_ob_types().enumerate() {
                if div.contains(a, t) {
                    pairs.push(format!("{activity}/{ob_type}"));
                }
            }
        }
        pairs.sort();
        assert_eq!(
            pairs,
            [
                "check/employee",
                "deny/employee",
                "deny/system",
                "grant/employee",
                "grant/system",
                "pay/employee",
                "pay/loan",
                "submit/system",
            ]
        );
    }

    #[test]
    fn divergence_applications() {
        // Figure 3 of van Detten et al.: the system and employees are leaves, loans are expanded
        // from grant (loan diverges only on pay) and payments from pay
        let locel = loan_log();
        let execs = extract_by_divergence(&locel, "application");
        assert_eq!(execs.len(), 4);

        let cases = [
            (
                vec!["application:a1", "system:s1", "employee:e1"],
                vec![1, 2, 4],
            ),
            (
                vec![
                    "application:a2",
                    "system:s1",
                    "employee:e1",
                    "loan:l1",
                    "payment:p1",
                    "payment:p2",
                    "employee:e2",
                ],
                vec![3, 6, 7, 9, 12],
            ),
            (
                vec!["application:a3", "system:s1", "employee:e1"],
                vec![5, 8, 10],
            ),
            (
                vec![
                    "application:a4",
                    "system:s1",
                    "employee:e1",
                    "loan:l2",
                    "payment:p3",
                    "payment:p4",
                    "employee:e3",
                ],
                vec![11, 13, 14, 15, 16],
            ),
        ];
        for (obs, evs) in cases {
            assert_case(&locel, &execs, &obs, &evs);
        }
    }

    #[test]
    fn divergence_expands_over_leaf_on_same_level() {
        // x diverges on p but not on q. From a1, x1 is reached through both in the same level, so
        // it is expanded: its events join the case, but a2 (start type) does not. From a2, x1 is
        // only reached through p and stays a leaf.
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("p", ["a:a1", "x:x1"]),
            ("p", ["a:a2", "x:x1"]),
            ("q", ["a:a1", "x:x1"]),
            ("r", ["x:x1", "y:y1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_divergence(&locel, "a");
        assert_eq!(execs.len(), 2);

        let ob = |id| locel.get_ob_by_id(id).unwrap();
        let ev = |i| locel.get_ev_by_id(format!("ev:{i}")).unwrap();
        let exec_a1 = execs
            .iter()
            .find(|ex| ex.contains_object(ob("a:a1")))
            .unwrap();
        let exec_a2 = execs
            .iter()
            .find(|ex| ex.contains_object(ob("a:a2")))
            .unwrap();

        assert_eq!(
            *exec_a1,
            ProcessExecution::new(
                vec![ob("a:a1"), ob("x:x1"), ob("y:y1")],
                vec![ev(1), ev(2), ev(3), ev(4)]
            )
        );
        assert_eq!(
            *exec_a2,
            ProcessExecution::new(vec![ob("a:a2"), ob("x:x1")], vec![ev(2)])
        );
    }

    #[test]
    fn divergence_no_such_type() {
        let execs = extract_by_divergence(&loan_log(), "nonexistent");
        assert!(execs.is_empty());
    }

    #[test]
    fn pruned_components_loan_log() {
        // Kept edges: submit, check, deny and grant to applications, grant to loans and pay to
        // payments. Pay to loans is pruned, so payments are split from their loan, which joins
        // as a leaf, like the system and employees.
        let locel = loan_log();
        let execs = extract_by_pruned_components(&locel);
        assert_eq!(execs.len(), 8);

        let cases: [(&[&str], &[usize]); 8] = [
            (&["application:a1", "system:s1", "employee:e1"], &[1, 2, 4]),
            (
                &["application:a2", "loan:l1", "system:s1", "employee:e1"],
                &[3, 6, 7],
            ),
            (&["application:a3", "system:s1", "employee:e1"], &[5, 8, 10]),
            (
                &["application:a4", "loan:l2", "system:s1", "employee:e1"],
                &[11, 13, 14],
            ),
            (
                &["payment:p1", "loan:l1", "employee:e1", "employee:e2"],
                &[9],
            ),
            (
                &["payment:p2", "loan:l1", "employee:e1", "employee:e2"],
                &[12],
            ),
            (
                &["payment:p3", "loan:l2", "employee:e1", "employee:e3"],
                &[15],
            ),
            (
                &["payment:p4", "loan:l2", "employee:e1", "employee:e3"],
                &[16],
            ),
        ];
        for (obs, evs) in cases {
            assert_case(&locel, &execs, obs, evs);
        }
    }

    #[test]
    fn pruned_components_event_with_all_edges_pruned() {
        // x diverges on p (x1's p-events differ) and so does y (y1's), so every edge is pruned
        // and each event is a case of its own, with its objects as leaves
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("p", ["x:x1", "y:y1"]),
            ("p", ["x:x1", "y:y2"]),
            ("p", ["x:x2", "y:y1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_pruned_components(&locel);
        assert_eq!(execs.len(), 3);
        for ex in &execs {
            assert_eq!((ex.objects().len(), ex.events().len()), (2, 1));
        }
    }

    #[test]
    fn quality_table_2() {
        // Table 2 of van Detten et al.: objects, events, E2O, correctness, simplicity, total. The
        // table lists payment correctness as 0.20, but the mean of its three shares is 0.208, and
        // its total of 0.34 only follows from 0.208.
        let locel = loan_log();
        let rows = [
            ("employee", [0.21, 0.50, 0.35, 0.35, 0.79, 0.49]),
            ("payment", [0.29, 0.25, 0.09, 0.21, 0.93, 0.34]),
            ("system", [0.07, 0.50, 0.17, 0.25, 0.70, 0.37]),
            ("loan", [0.14, 0.38, 0.13, 0.22, 0.87, 0.35]),
            ("application", [0.29, 0.75, 0.26, 0.43, 0.87, 0.58]),
        ];
        let cc = ("cc", [1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);

        for (notion, expected) in rows.into_iter().chain([cc]) {
            let execs = if notion == "cc" {
                extract_by_connected_components(&locel)
            } else {
                extract_by_flattening(&locel, notion)
            };
            let q = quality(&execs, &locel);
            let actual = [
                q.objects,
                q.events,
                q.e2o,
                q.correctness,
                q.simplicity,
                q.total,
            ];
            let names = [
                "objects",
                "events",
                "e2o",
                "correctness",
                "simplicity",
                "total",
            ];
            for i in 0..6 {
                assert_close(actual[i], expected[i], &format!("{notion} {}", names[i]));
            }
        }
    }

    #[test]
    fn quality_divergence_applications() {
        // Fig. 3 of van Detten et al.: only s1 and e1 occur in several cases; every event and
        // edge occurs in exactly one. Cases have 6, 12, 6 and 12 nodes out of 30. The paper
        // reports a total of 0.80; the exact value is 0.807.
        let locel = loan_log();
        let q = quality(&extract_by_divergence(&locel, "application"), &locel);
        assert_eq!(q.objects, 12.0 / 14.0);
        assert_eq!(q.events, 1.0);
        assert_eq!(q.e2o, 1.0);
        assert_close(q.simplicity, 0.7, "simplicity");
        assert_close(q.total, 0.807, "total");
    }

    #[test]
    fn quality_pruned_components() {
        // Every event and edge occurs in exactly one case; only the applications and payments
        // occur in exactly one. The 8 cases have 46 nodes together; the log has 30.
        let locel = loan_log();
        let q = quality(&extract_by_pruned_components(&locel), &locel);
        assert_eq!(q.objects, 8.0 / 14.0);
        assert_eq!(q.events, 1.0);
        assert_eq!(q.e2o, 1.0);
        assert_close(q.simplicity, 1.0 - 46.0 / 8.0 / 30.0, "simplicity");
        assert_close(q.total, 0.832, "total");
    }

    #[test]
    fn divergence_best_loan_log() {
        // The paper picks applications with a total of 0.80 (exactly 0.807)
        let locel = loan_log();
        let (start_type, q, execs) = extract_by_divergence_best(&locel).unwrap();
        assert_eq!(start_type, "application");
        assert_close(q.total, 0.807, "total");
        assert_eq!(execs.len(), 4);
    }

    #[test]
    fn quality_no_executions() {
        let locel = loan_log();
        let q = quality(&[], &locel);
        assert_eq!((q.correctness, q.simplicity, q.total), (0.0, 1.0, 0.0));
    }
}
