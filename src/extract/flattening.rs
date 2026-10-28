//! Extraction by flattening, called the traditional case notion in van Detten et al., "A
//! Framework for Advanced Case Notions in Object-Centric Process Mining" (ICPM 2024 Workshops).
//!
//! One execution per object of the given type, containing only that object and all its events.

use std::collections::HashSet;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
};

use crate::execution::ProcessExecution;

/// Extract one process execution per object of `object_type`, consisting of that object and
/// all events it participates in. Other objects of those events are not included.
pub fn extract_by_flattening(locel: &SlimLinkedOCEL, object_type: &str) -> Vec<ProcessExecution> {
    locel
        .get_obs_of_type(object_type)
        .map(|&ob| ProcessExecution {
            objects: HashSet::from([ob]),
            events: locel.get_e2o_rev(ob).map(|(_, &ev)| ev).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::loan_log;

    #[test]
    fn flattening_employees() {
        // Figure 2 of van Detten et al.: e1 takes part in 12 events, e2 and e3 in 2 payments each
        let locel = loan_log();
        let execs = extract_by_flattening(&locel, "employee");
        assert_eq!(execs.len(), 3);

        for (id, n_events) in [("employee:e1", 12), ("employee:e2", 2), ("employee:e3", 2)] {
            let ob = locel.get_ob_by_id(id).unwrap();
            let exec = execs.iter().find(|ex| ex.objects.contains(&ob)).unwrap();
            assert_eq!(exec.objects, HashSet::from([ob]), "only the object itself");
            assert_eq!(exec.events.len(), n_events, "events of {id}");
        }
    }

    #[test]
    fn flattening_no_such_type() {
        let execs = extract_by_flattening(&loan_log(), "nonexistent");
        assert!(execs.is_empty());
    }
}
