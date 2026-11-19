//! Extraction by leading type (Adams et al., "Defining Cases and Variants for Object-Centric
//! Event Data", ICPM 2022).
//!
//! One execution per object of the leading type: a BFS over the object graph from that object
//! keeps, per object type, only the nearest objects. Executions may overlap.

use std::collections::{HashMap, HashSet};

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

use super::connected_components::UnionFind;
use super::divergence::{Quality, best_by_quality};
use crate::execution::ProcessExecution;

/// Extract process executions using the leading-type approach.
///
/// Each leading-type object becomes a seed. For each seed, BFS computes the distance to every
/// reachable object. An object `o'` is included in the seed's execution iff no other object of
/// the same type as `o'` is strictly closer to the seed (per the paper's definition). This means
/// objects equidistant from two seeds appear in both, and a farther same-type object is excluded
/// even if it would otherwise be the nearest object to a different seed.
///
/// An event is included in an execution if at least one of its objects belongs to the cluster.
/// Objects unreachable from a seed are silently omitted from that execution.
///
/// The BFS stops after the first level by which every object type of the seed's connected
/// component has been reached, since all farther objects are excluded.
pub fn extract_by_leading_type(locel: &SlimLinkedOCEL, leading_type: &str) -> Vec<ProcessExecution> {
    let ix = |ob: ObjectIndex| ob.into_inner() as usize;
    let n_ob_types = locel.get_ob_types().count();

    // Number of distinct object types per connected component, keyed by union-find root
    let mut uf = UnionFind::new(locel.get_num_obs());
    for ev in locel.get_all_evs() {
        let mut objects = ev.get_e2o(locel).map(|&ob| ix(ob));
        if let Some(first) = objects.next() {
            for ob in objects {
                uf.union(first, ob);
            }
        }
    }
    let mut types_by_root: HashMap<usize, HashSet<usize>> = HashMap::new();
    for ob in locel.get_all_obs() {
        types_by_root
            .entry(uf.find(ix(ob)))
            .or_default()
            .insert(ob.get_ob(locel).object_type);
    }

    // Shared across seeds and reset only at the reached entries after each BFS, so a seed costs
    // time proportional to what it reaches rather than to the size of the log.
    let mut dist = vec![u32::MAX; locel.get_num_obs()];
    let mut ev_seen = vec![false; locel.get_num_evs()];
    let mut seen_evs: Vec<EventIndex> = Vec::new();

    locel
        .get_obs_of_type(leading_type)
        .map(|&seed| {
            let n_types = types_by_root[&uf.find(ix(seed))].len();
            // Minimum distance per object type, u32::MAX if not reached yet. Objects are
            // reached in BFS order, so the first object of a type is a closest one.
            let mut min_dist_by_type = vec![u32::MAX; n_ob_types];
            min_dist_by_type[seed.get_ob(locel).object_type] = 0;
            let mut n_types_reached = 1;

            // BFS from seed. `reached` doubles as the queue: objects are appended when first
            // reached and processed in that order.
            let mut reached = vec![seed];
            dist[ix(seed)] = 0;
            let mut head = 0;
            let mut level = u32::MAX;
            while let Some(&o) = reached.get(head) {
                head += 1;
                let d = dist[ix(o)];
                // At the first object of a level, `reached` holds exactly the objects up to that
                // distance, so if all types are reached, no farther object can be included
                if d != level {
                    level = d;
                    if n_types_reached == n_types {
                        break;
                    }
                }
                for &ev in o.get_e2o_rev(locel) {
                    if ev_seen[ev.into_inner() as usize] {
                        continue;
                    }
                    ev_seen[ev.into_inner() as usize] = true;
                    seen_evs.push(ev);
                    for &ob in ev.get_e2o(locel) {
                        if dist[ix(ob)] == u32::MAX {
                            dist[ix(ob)] = d + 1;
                            reached.push(ob);
                            let min_dist = &mut min_dist_by_type[ob.get_ob(locel).object_type];
                            if *min_dist == u32::MAX {
                                *min_dist = d + 1;
                                n_types_reached += 1;
                            }
                        }
                    }
                }
            }

            // Include objects whose distance equals their type's minimum
            let objects: Vec<ObjectIndex> = reached
                .iter()
                .copied()
                .filter(|&ob| dist[ix(ob)] == min_dist_by_type[ob.get_ob(locel).object_type])
                .collect();

            for &ob in &reached {
                dist[ix(ob)] = u32::MAX;
            }
            for ev in seen_evs.drain(..) {
                ev_seen[ev.into_inner() as usize] = false;
            }

            // Include all events that touch at least one object in this cluster, marking them in
            // `ev_seen` to skip duplicates
            let mut events: Vec<EventIndex> = Vec::new();
            for ob in &objects {
                for &ev in ob.get_e2o_rev(locel) {
                    if !ev_seen[ev.into_inner() as usize] {
                        ev_seen[ev.into_inner() as usize] = true;
                        events.push(ev);
                    }
                }
            }
            for &ev in &events {
                ev_seen[ev.into_inner() as usize] = false;
            }

            ProcessExecution::new(objects, events)
        })
        .collect()
}

/// Run [`extract_by_leading_type`] for every object type and return the leading type whose
/// executions have the highest total [`quality`](super::quality), with that quality and those
/// executions, as van Detten et al. do for their advanced notion. Ties go to the first type;
/// `None` if the log has no object types.
pub fn extract_by_leading_type_best(
    locel: &SlimLinkedOCEL,
) -> Option<(&str, Quality, Vec<ProcessExecution>)> {
    best_by_quality(locel, extract_by_leading_type)
}

#[cfg(test)]
mod tests {
    use process_mining::core::chrono;

    use super::*;

    #[test]
    fn leading_type_shared_object() {
        // Two orders each connected to a shared courier via separate events.
        // Leading type = "order" → two executions.
        // c1 is the nearest courier to both seeds (distance 1), so per the definition
        // it is included in both executions (no other courier is strictly closer to either seed).
        // Both executions also contain both events because c1 participates in both.
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("ship", ["order:o1", "courier:c1"]),
            ("ship", ["order:o2", "courier:c1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_leading_type(&locel, "order");
        assert_eq!(execs.len(), 2);

        let o1_idx = locel.get_ob_by_id("order:o1").unwrap();
        let o2_idx = locel.get_ob_by_id("order:o2").unwrap();
        let c1_idx = locel.get_ob_by_id("courier:c1").unwrap();
        let e1_idx = locel.get_ev_by_id("ev:1").unwrap();
        let e2_idx = locel.get_ev_by_id("ev:2").unwrap();

        let exec_o1 = execs
            .iter()
            .find(|ex| ex.contains_object(o1_idx))
            .unwrap();
        let exec_o2 = execs
            .iter()
            .find(|ex| ex.contains_object(o2_idx))
            .unwrap();

        // c1 is duplicated into both executions
        assert!(exec_o1.contains_object(c1_idx));
        assert!(exec_o2.contains_object(c1_idx));

        // both executions see both events (via c1)
        assert!(exec_o1.contains_event(e1_idx));
        assert!(exec_o1.contains_event(e2_idx));
        assert!(exec_o2.contains_event(e1_idx));
        assert!(exec_o2.contains_event(e2_idx));
    }

    #[test]
    fn leading_type_early_stop() {
        // From o1: items x1, x2 at distance 1, packages p1, p2 at 2 (both must be kept, though
        // p1 alone already completes the types), item x3 at 3 (excluded), truck t1 at 4 (kept,
        // so the BFS must not stop before it)
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("a", ["order:o1", "item:x1", "item:x2"]),
            ("b", ["item:x1", "package:p1"]),
            ("c", ["item:x2", "package:p2"]),
            ("d", ["package:p2", "item:x3"]),
            ("e", ["item:x3", "truck:t1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_leading_type(&locel, "order");
        assert_eq!(execs.len(), 1);
        let mut objects: Vec<ObjectIndex> = [
            "order:o1", "item:x1", "item:x2", "package:p1", "package:p2", "truck:t1",
        ]
        .iter()
        .map(|id| locel.get_ob_by_id(id).unwrap())
        .collect();
        objects.sort_unstable();
        assert_eq!(execs[0].objects(), objects);
        assert_eq!(execs[0].events().len(), 5);
    }

    #[test]
    fn leading_type_no_such_type() {
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_leading_type(&locel, "nonexistent");
        assert!(execs.is_empty());
    }

    #[test]
    fn leading_type_best_has_highest_total() {
        let locel = crate::fixtures::loan_log();
        let (best_type, q, execs) = extract_by_leading_type_best(&locel).unwrap();
        assert_eq!(execs, extract_by_leading_type(&locel, best_type));
        assert_eq!(q, super::super::quality(&execs, &locel));
        for ob_type in locel.get_ob_types() {
            let other = super::super::quality(&extract_by_leading_type(&locel, ob_type), &locel);
            assert!(other.total <= q.total, "{ob_type} beats {best_type}");
        }
    }
}
