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
pub fn extract_by_leading_type(locel: &SlimLinkedOCEL, leading_type: &str) -> Vec<ProcessExecution> {
    let ix = |ob: ObjectIndex| ob.into_inner() as usize;
    // Shared across seeds and reset only at the reached entries after each BFS, so a seed costs
    // time proportional to what it reaches rather than to the size of the log.
    let mut dist = vec![u32::MAX; locel.get_num_obs()];

    locel
        .get_obs_of_type(leading_type)
        .map(|&seed| {
            // BFS from seed to find distances to all reachable objects. `reached` doubles as the
            // queue: objects are appended when first reached and processed in that order.
            let mut reached = vec![seed];
            dist[ix(seed)] = 0;
            let mut head = 0;
            while let Some(&o) = reached.get(head) {
                head += 1;
                let d = dist[ix(o)];
                for (_, ev) in locel.get_e2o_rev(o) {
                    for (_, &ob) in locel.get_e2o(ev) {
                        if dist[ix(ob)] == u32::MAX {
                            dist[ix(ob)] = d + 1;
                            reached.push(ob);
                        }
                    }
                }
            }

            // For each object type, find the minimum distance among reachable objects of that
            // type. `reached` is in BFS order, so the first object seen of a type is the closest.
            let mut min_dist_by_type: HashMap<usize, u32> = HashMap::new();
            for &ob in &reached {
                min_dist_by_type
                    .entry(ob.get_ob(locel).object_type)
                    .or_insert(dist[ix(ob)]);
            }

            // Include objects whose distance equals their type's minimum
            let objects: HashSet<ObjectIndex> = reached
                .iter()
                .copied()
                .filter(|&ob| dist[ix(ob)] == min_dist_by_type[&ob.get_ob(locel).object_type])
                .collect();

            for &ob in &reached {
                dist[ix(ob)] = u32::MAX;
            }

            // Include all events that touch at least one object in this cluster
            let events: HashSet<EventIndex> = objects
                .iter()
                .flat_map(|ob| locel.get_e2o_rev(ob))
                .map(|(_, &ev)| ev)
                .collect();

            ProcessExecution { objects, events }
        })
        .collect()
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
            .find(|ex| ex.objects.contains(&o1_idx))
            .unwrap();
        let exec_o2 = execs
            .iter()
            .find(|ex| ex.objects.contains(&o2_idx))
            .unwrap();

        // c1 is duplicated into both executions
        assert!(exec_o1.objects.contains(&c1_idx));
        assert!(exec_o2.objects.contains(&c1_idx));

        // both executions see both events (via c1)
        assert!(exec_o1.events.contains(&e1_idx));
        assert!(exec_o1.events.contains(&e2_idx));
        assert!(exec_o2.events.contains(&e1_idx));
        assert!(exec_o2.events.contains(&e2_idx));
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
}
