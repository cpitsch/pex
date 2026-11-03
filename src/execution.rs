use process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::{
    EventIndex, ObjectIndex,
};

/// A process execution: a set of objects and the events that involve them, as
/// indices into the [`SlimLinkedOCEL`] it was extracted from.
///
/// Both sets are stored sorted and deduplicated.
///
/// [`SlimLinkedOCEL`]: process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::SlimLinkedOCEL
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProcessExecution {
    objects: Vec<ObjectIndex>,
    events: Vec<EventIndex>,
}

impl ProcessExecution {
    /// Create an execution from objects and events in any order, possibly with duplicates.
    /// Cheap for input that is already sorted.
    pub fn new(mut objects: Vec<ObjectIndex>, mut events: Vec<EventIndex>) -> Self {
        objects.sort_unstable();
        objects.dedup();
        events.sort_unstable();
        events.dedup();
        ProcessExecution { objects, events }
    }

    /// The objects, sorted by index
    pub fn objects(&self) -> &[ObjectIndex] {
        &self.objects
    }

    /// The events, sorted by index
    pub fn events(&self) -> &[EventIndex] {
        &self.events
    }

    /// Whether `ob` is in the execution, by binary search
    pub fn contains_object(&self, ob: ObjectIndex) -> bool {
        self.objects.binary_search(&ob).is_ok()
    }

    /// Whether `ev` is in the execution, by binary search
    pub fn contains_event(&self, ev: EventIndex) -> bool {
        self.events.binary_search(&ev).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use process_mining::core::chrono;
    use process_mining::core::event_data::object_centric::linked_ocel::{
        LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
    };

    use super::*;

    #[test]
    fn new_sorts_and_dedups() {
        let locel: SlimLinkedOCEL = process_mining::ocel![
            events:
            ("a", ["order:o1", "item:x1"]),
            ("b", ["item:x2"]),
            o2o:
        ]
        .into();
        let obs: Vec<ObjectIndex> = locel.get_all_obs().collect();
        let evs: Vec<EventIndex> = locel.get_all_evs().collect();
        let pe = ProcessExecution::new(
            vec![obs[2], obs[0], obs[2]],
            vec![evs[1], evs[0], evs[1]],
        );
        assert_eq!(pe.objects(), [obs[0], obs[2]]);
        assert_eq!(pe.events(), [evs[0], evs[1]]);
        assert!(pe.contains_object(obs[2]));
        assert!(!pe.contains_object(obs[1]));
        assert!(pe.contains_event(evs[1]));
    }
}
