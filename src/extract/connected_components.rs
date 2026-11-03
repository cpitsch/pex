//! Extraction by connected components (Adams et al., "Defining Cases and Variants for
//! Object-Centric Event Data", ICPM 2022).
//!
//! Each connected component of the object graph is one execution. Computed with a single
//! union-find pass over the events.

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

use crate::execution::ProcessExecution;

// Used to find connected components in one pass through the data: Initially,
// each object is in its own component. Then, whenever we see two co-occurring
// objects we merge their groups.
pub(crate) struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<usize>,
}

impl UnionFind {
    pub(crate) fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    pub(crate) fn find(&mut self, mut x: usize) -> usize {
        // Find root
        let mut root = x;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        // Path compression
        while self.parent[x] != root {
            let next = self.parent[x];
            self.parent[x] = root;
            x = next;
        }
        root
    }

    pub(crate) fn union(&mut self, x: usize, y: usize) {
        let rx = self.find(x);
        let ry = self.find(y);
        if rx == ry {
            return;
        }
        match self.rank[rx].cmp(&self.rank[ry]) {
            std::cmp::Ordering::Less => self.parent[rx] = ry,
            std::cmp::Ordering::Greater => self.parent[ry] = rx,
            std::cmp::Ordering::Equal => {
                self.parent[ry] = rx;
                self.rank[rx] += 1;
            }
        }
    }
}

/// Extract process executions as the weakly connected components of the object
/// graph.
///
/// Two objects are in the same component iff they are both related to the same
/// event (directly or transitively). Each component, together with all events
/// that touch it, forms one execution.
pub fn extract_by_connected_components(locel: &SlimLinkedOCEL) -> Vec<ProcessExecution> {
    // Object indices are dense, so they double as union-find ids
    let ix = |ob: ObjectIndex| ob.into_inner() as usize;
    let mut uf = UnionFind::new(locel.get_num_obs());

    // Union all objects that co-participate in the same event
    for ev in locel.get_all_evs() {
        let mut objects = ev.get_e2o(locel).map(|&ob| ix(ob));
        if let Some(first) = objects.next() {
            for ob in objects {
                uf.union(first, ob);
            }
        }
    }

    // Number components in order of their first object, so the output order is deterministic.
    // Objects and events are visited in index order, so each component's lists come out sorted.
    let mut component_of_root = vec![usize::MAX; locel.get_num_obs()];
    let mut components: Vec<(Vec<ObjectIndex>, Vec<EventIndex>)> = Vec::new();
    for ob in locel.get_all_obs() {
        let root = uf.find(ix(ob));
        if component_of_root[root] == usize::MAX {
            component_of_root[root] = components.len();
            components.push((Vec::new(), Vec::new()));
        }
        components[component_of_root[root]].0.push(ob);
    }

    // Assign each event to the component of its first object
    for ev in locel.get_all_evs() {
        if let Some(&ob) = ev.get_e2o(locel).next() {
            components[component_of_root[uf.find(ix(ob))]].1.push(ev);
        }
        // Events with no E2O relationships are dropped (not part of any execution)
    }

    components
        .into_iter()
        .map(|(objects, events)| ProcessExecution::new(objects, events))
        .collect()
}

#[cfg(test)]
mod tests {
    use process_mining::core::chrono;

    use super::*;

    #[test]
    fn cc_single_event() {
        // One event linking two objects → one execution
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1", "order:o2"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 1);
        assert_eq!(execs[0].objects().len(), 2);
        assert_eq!(execs[0].events().len(), 1);
    }

    #[test]
    fn cc_two_disconnected_components() {
        // Two isolated events with separate objects → two executions
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("place", ["order:o1"]),
            ("place", ["order:o2"]),
            o2o:
        ]
        .into();
        let execs = extract_by_connected_components(&locel);
        assert_eq!(execs.len(), 2);
        for ex in &execs {
            assert_eq!(ex.objects().len(), 1);
            assert_eq!(ex.events().len(), 1);
        }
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
        assert_eq!(
            executions.len(),
            2,
            "should produce exactly 2 connected components"
        );

        let o1 = locel.get_ob_by_id("Type1:o1").unwrap();
        let o2 = locel.get_ob_by_id("Type1:o2").unwrap();
        let m1 = locel.get_ob_by_id("Type2:m1").unwrap();
        let m2 = locel.get_ob_by_id("Type2:m2").unwrap();
        let m3 = locel.get_ob_by_id("Type2:m3").unwrap();
        let m4 = locel.get_ob_by_id("Type2:m4").unwrap();

        let pe_left = executions
            .iter()
            .find(|pe| pe.contains_object(o1))
            .unwrap();
        let pe_right = executions
            .iter()
            .find(|pe| pe.contains_object(o2))
            .unwrap();

        // Left component: {o1, m1, m2} with 6 events (e1–e6)
        assert_eq!(pe_left.objects().len(), 3);
        assert!(pe_left.contains_object(m1));
        assert!(pe_left.contains_object(m2));
        assert_eq!(pe_left.events().len(), 6);

        // Right component: {o2, m3, m4} with 6 events (e7–e12)
        assert_eq!(pe_right.objects().len(), 3);
        assert!(pe_right.contains_object(m3));
        assert!(pe_right.contains_object(m4));
        assert_eq!(pe_right.events().len(), 6);
    }
}
