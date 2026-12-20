use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use petgraph::algo::is_isomorphic_matching;
use petgraph::graph::{DiGraph, NodeIndex};
use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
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

/// Builds execution graphs, reusing buffers indexed by `into_inner()` across executions.
/// Only the entries of the current execution are set, and they are reset afterwards.
struct GraphBuilder {
    n_ob_types: usize,
    in_objects: Vec<bool>,
    node_of_ev: Vec<Option<NodeIndex>>,
    ev_obs: Vec<ObjectIndex>,
    ob_evs: Vec<(EventIndex, NodeIndex)>,
    edges: Vec<(NodeIndex, NodeIndex, usize)>,
}

impl GraphBuilder {
    fn new(locel: &SlimLinkedOCEL) -> Self {
        GraphBuilder {
            n_ob_types: locel.get_ob_types().count(),
            in_objects: vec![false; locel.get_num_obs()],
            node_of_ev: vec![None; locel.get_num_evs()],
            ev_obs: Vec::new(),
            ob_evs: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn build(
        &mut self,
        pe: &ProcessExecution,
        locel: &SlimLinkedOCEL,
    ) -> DiGraph<EventLabel, Vec<usize>> {
        let mut graph: DiGraph<EventLabel, Vec<usize>> = DiGraph::new();
        for &ob in pe.objects() {
            self.in_objects[ob.into_inner() as usize] = true;
        }

        // Build one node per event. An event can relate to an object several times (with
        // different qualifiers), so its objects are deduplicated before counting.
        for &ev in pe.events() {
            self.ev_obs.clear();
            self.ev_obs.extend(
                ev.get_e2o(locel)
                    .filter(|ob| self.in_objects[ob.into_inner() as usize]),
            );
            self.ev_obs.sort_unstable();
            self.ev_obs.dedup();
            let mut ob_type_counts = vec![0usize; self.n_ob_types];
            for ob in &self.ev_obs {
                ob_type_counts[ob.get_ob(locel).object_type] += 1;
            }
            let node = graph.add_node(EventLabel {
                activity: ev.get_ev(locel).event_type,
                ob_type_counts,
            });
            self.node_of_ev[ev.into_inner() as usize] = Some(node);
        }

        // Build edges: for each object, connect only *consecutive* events in that
        // object's timeline (the paper's directly-follows relation, Definition 2),
        // not every pair. `get_e2o_rev` lists each event once, ordered by event index rather
        // than time, so sort by (timestamp, event) before pairing up neighbors.
        self.edges.clear();
        for &ob in pe.objects() {
            let ob_type = ob.get_ob(locel).object_type;
            self.ob_evs.clear();
            self.ob_evs.extend(
                ob.get_e2o_rev(locel)
                    .filter_map(|&ev| Some((ev, self.node_of_ev[ev.into_inner() as usize]?))),
            );
            self.ob_evs
                .sort_by_key(|&(ev, _)| (locel.get_ev_time(ev), ev));
            for pair in self.ob_evs.windows(2) {
                self.edges.push((pair[0].1, pair[1].1, ob_type));
            }
        }

        // Objects sharing a consecutive pair of events share one edge
        self.edges.sort_unstable();
        for run in self.edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let mut label = vec![0; self.n_ob_types];
            for &(_, _, ob_type) in run {
                label[ob_type] += 1;
            }
            graph.add_edge(run[0].0, run[0].1, label);
        }

        for &ob in pe.objects() {
            self.in_objects[ob.into_inner() as usize] = false;
        }
        for &ev in pe.events() {
            self.node_of_ev[ev.into_inner() as usize] = None;
        }
        graph
    }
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
    let mut builder = GraphBuilder::new(locel);
    let mut variants: Vec<Variant> = Vec::new();
    let mut variants_by_fingerprint: HashMap<_, Vec<usize>> = HashMap::new();

    for (i, pe) in executions.iter().enumerate() {
        let g = builder.build(pe, locel);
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
        assert_eq!(
            variants.len(),
            1,
            "both executions should map to the same variant"
        );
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
        assert_eq!(
            variants.len(),
            2,
            "different activities → different variants"
        );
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
        let mut builder = GraphBuilder::new(&locel);
        assert_eq!(
            fingerprint(&builder.build(&execs[0], &locel)),
            fingerprint(&builder.build(&execs[1], &locel)),
        );
        assert_eq!(compute_variants(&execs, &locel).len(), 2);
    }

    #[test]
    fn repeated_relation_counts_once() {
        // `a` relates to x1 twice: x1 counts once in a's label, and there is no self-loop
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("a", ["item:x1", "item:x1"]),
            ("b", ["item:x1"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        let g = GraphBuilder::new(&locel).build(&execs[0], &locel);
        assert_eq!(g.node_count(), 2);
        assert!(
            g.node_weights()
                .all(|label| label.ob_type_counts == vec![1])
        );
        assert_eq!(g.edge_count(), 1);
        assert!(g.edge_weights().all(|label| *label == vec![1]));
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
        assert_eq!(
            variants.len(),
            2,
            "the two executions are structurally distinct variants"
        );
    }
}
