use std::collections::HashSet;

use process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::{
    EventIndex, ObjectIndex,
};

/// A process execution: a set of objects and the events that involve them, as
/// indices into the [`SlimLinkedOCEL`] it was extracted from.
///
/// [`SlimLinkedOCEL`]: process_mining::core::event_data::object_centric::linked_ocel::slim_linked_ocel::SlimLinkedOCEL
#[derive(Debug)]
pub struct ProcessExecution {
    pub objects: HashSet<ObjectIndex>,
    pub events: HashSet<EventIndex>,
}
