use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use petgraph::algo::is_isomorphic_matching;
use petgraph::graph::{DiGraph, NodeIndex};
use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, SlimLinkedOCEL},
};

use crate::execution::ProcessExecution;

/// Node label for a projected execution graph.
///
/// `activity` is the event's event type index in the [`SlimLinkedOCEL`].
/// `ob_type_counts[i]` is the count of objects of the object type with index `i`
/// participating in that event (restricted to the execution's object set).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EventLabel {
    pub activity: usize,
    pub ob_type_counts: Vec<usize>,
}

/// A variant class: a canonical projected execution graph and the indices of all
/// executions that are isomorphic to it.
///
/// Edge labels are `Vec<usize>` counting objects of each object type shared
/// between the two connected events.
#[derive(Debug)]
pub struct Variant {
    pub graph: DiGraph<EventLabel, Vec<usize>>,
    pub executions: Vec<usize>,
}

fn to_execution_graph(
    pe: &ProcessExecution,
    locel: &SlimLinkedOCEL,
    n_ob_types: usize,
) -> DiGraph<EventLabel, Vec<usize>> {
    let mut graph: DiGraph<EventLabel, Vec<usize>> = DiGraph::new();

    // Build one node per event
    let mut ev_nodes: HashMap<EventIndex, NodeIndex> = HashMap::with_capacity(pe.events.len());
    for &ev in &pe.events {
        let mut ob_type_counts = vec![0usize; n_ob_types];
        for (_, ob) in locel.get_e2o(ev) {
            if pe.objects.contains(ob) {
                ob_type_counts[ob.get_ob(locel).object_type] += 1;
            }
        }
        let node = graph.add_node(EventLabel {
            activity: ev.get_ev(locel).event_type,
            ob_type_counts,
        });
        ev_nodes.insert(ev, node);
    }

    // Build edges: for each object, connect only *consecutive* events in that
    // object's timeline (the paper's directly-follows relation, Definition 2),
    // not every pair. `get_e2o_rev` makes no ordering guarantee, so sort by
    // (timestamp, event) explicitly before pairing up neighbors.
    let mut edge_map: HashMap<(EventIndex, EventIndex), Vec<usize>> = HashMap::new();
    for &ob in &pe.objects {
        let ob_type = ob.get_ob(locel).object_type;
        let mut evs: Vec<EventIndex> = locel
            .get_e2o_rev(ob)
            .map(|(_, &ev)| ev)
            .filter(|ev| pe.events.contains(ev))
            .collect();
        evs.sort_by_key(|&ev| (locel.get_ev_time(ev), ev));
        for pair in evs.windows(2) {
            edge_map
                .entry((pair[0], pair[1]))
                .or_insert_with(|| vec![0; n_ob_types])[ob_type] += 1;
        }
    }

    for ((ea, eb), label) in edge_map {
        graph.add_edge(ev_nodes[&ea], ev_nodes[&eb], label);
    }

    graph
}

/// Isomorphism invariant: node and edge counts plus order-independent hashes of the node and
/// edge labels. Isomorphic graphs always share it, so only graphs with equal fingerprints need
/// the full isomorphism check.
fn fingerprint(graph: &DiGraph<EventLabel, Vec<usize>>) -> (usize, usize, u64, u64) {
    fn hash_sum<'a, T: Hash + 'a>(labels: impl Iterator<Item = &'a T>) -> u64 {
        labels
            .map(|label| {
                let mut hasher = DefaultHasher::new();
                label.hash(&mut hasher);
                hasher.finish()
            })
            .fold(0, u64::wrapping_add)
    }
    (
        graph.node_count(),
        graph.edge_count(),
        hash_sum(graph.node_weights()),
        hash_sum(graph.edge_weights()),
    )
}

/// Group process executions into variant classes.
///
/// Two executions belong to the same variant iff their projected execution graphs
/// (per Definition 7 of Adams et al.) are isomorphic under exact node- and edge-label
/// matching.
///
/// Returns one `Variant` per distinct class, in order of first occurrence.
pub fn compute_variants(executions: &[ProcessExecution], locel: &SlimLinkedOCEL) -> Vec<Variant> {
    let n_ob_types = locel.get_ob_types().count();

    let mut variants: Vec<Variant> = Vec::new();
    let mut variants_by_fingerprint: HashMap<_, Vec<usize>> = HashMap::new();

    for (i, pe) in executions.iter().enumerate() {
        let g = to_execution_graph(pe, locel, n_ob_types);
        let candidates = variants_by_fingerprint.entry(fingerprint(&g)).or_default();
        let matched = candidates.iter().copied().find(|&j| {
            is_isomorphic_matching(&variants[j].graph, &g, |a, b| a == b, |a, b| a == b)
        });
        match matched {
            Some(j) => variants[j].executions.push(i),
            None => {
                candidates.push(variants.len());
                variants.push(Variant {
                    graph: g,
                    executions: vec![i],
                });
            }
        }
    }

    variants
}

#[cfg(test)]
mod tests {
    use process_mining::core::chrono;

    use crate::extract::extract_by_connected_components;

    use super::*;

    #[test]
    fn same_variant_structurally_identical() {
        // Two isolated executions: each has one "place" event connected to one "order" object
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1"]),
            ("place", ["order:o2"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 2);
        let variants = compute_variants(&execs, &locel);
        assert_eq!(variants.len(), 1, "both executions should map to the same variant");
        assert_eq!(variants[0].executions.len(), 2);
    }

    #[test]
    fn different_variants_different_activities() {
        // Two isolated executions with different activity labels → different variants
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1"]),
            ("pay",   ["order:o2"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 2);
        let variants = compute_variants(&execs, &locel);
        assert_eq!(variants.len(), 2, "different activities → different variants");
    }

    #[test]
    fn single_execution_one_variant() {
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        let variants = compute_variants(&execs, &locel);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].executions, vec![0]);
    }

    #[test]
    fn edges_are_directly_follows_not_transitive_closure() {
        // One object touching three events: the directly-follows relation (Definition 2)
        // should connect only consecutive events (e1->e2, e2->e3) — 2 edges, not all
        // 3 pairs as a transitive closure would.
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("e1", ["order:o1"]),
            ("e2", ["order:o1"]),
            ("e3", ["order:o1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 1);
        let variants = compute_variants(&execs, &locel);
        assert_eq!(variants.len(), 1);
        assert_eq!(
            variants[0].graph.edge_count(),
            2,
            "should connect only consecutive events, not every pair"
        );
    }

    #[test]
    fn same_fingerprint_different_variants() {
        // Same label multisets (A–D with one item, E with two, every edge one item), but the
        // item paths differ: A→B→E, C→D→E versus A→D→E, C→B→E
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("A", ["item:x1"]),
            ("B", ["item:x1"]),
            ("C", ["item:x2"]),
            ("D", ["item:x2"]),
            ("E", ["item:x1", "item:x2"]),
            ("A", ["item:x3"]),
            ("D", ["item:x3"]),
            ("C", ["item:x4"]),
            ("B", ["item:x4"]),
            ("E", ["item:x3", "item:x4"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 2);
        let n_ob_types = locel.get_ob_types().count();
        assert_eq!(
            fingerprint(&to_execution_graph(&execs[0], &locel, n_ob_types)),
            fingerprint(&to_execution_graph(&execs[1], &locel, n_ob_types)),
        );
        assert_eq!(compute_variants(&execs, &locel).len(), 2);
    }

    /// Reproduce the example from Figure 3 of Adams et al., "Defining Cases and
    /// Variants for Object-Centric Event Data"
    ///
    /// OCEL:
    ///
    ///  Event | Type1 | Type2
    ///  -------------------------
    ///  e1    |       | m1
    ///  e2    |       | m2
    ///  e3    | o1    | m1, m2
    ///  e4    | o1    |
    ///  e5    |       | m1, m2
    ///  e6    | o1    |
    ///  e7    | o2    | m3, m4
    ///  e8    | o2    |
    ///  e9    |       | m3
    ///  e10   |       | m4
    ///  e11   |       | m3, m4
    ///  e12   | o2    | m3, m4
    ///
    ///  -> Connected components: {o1, m1, m2} and {o2, m3, m4}.
    #[test]
    fn paper_example() {
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("e1",  ["Type2:m1"]),
            ("e2",  ["Type2:m2"]),
            ("e3",  ["Type1:o1", "Type2:m1", "Type2:m2"]),
            ("e4",  ["Type1:o1"]),
            ("e5",  ["Type2:m1", "Type2:m2"]),
            ("e6",  ["Type1:o1"]),
            ("e7",  ["Type1:o2", "Type2:m3", "Type2:m4"]),
            ("e8",  ["Type1:o2"]),
            ("e9",  ["Type2:m3"]),
            ("e10", ["Type2:m4"]),
            ("e11", ["Type2:m3", "Type2:m4"]),
            ("e12", ["Type1:o2", "Type2:m3", "Type2:m4"]),
            o2o:
        ]
        .into();
        let executions = extract_by_connected_components(&locel);

        // The two executions have structurally different graphs:
        // Left:  one event touches Type1 + 2×Type2 (e3); two events touch Type1 alone (e4, e6)
        // Right: two events touch Type1 + 2×Type2 (e7, e12); one event touches Type1 alone (e8)
        let variants = compute_variants(&executions, &locel);
        assert_eq!(variants.len(), 2, "the two executions are structurally distinct variants");
    }
}
