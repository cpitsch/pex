//! Dropping redundant E2O relationships before testing. A cell (activity, object type) whose
//! objects are recomputed exactly, at every event, through recorded O2O relationships from the
//! objects of another type at the same event (`process_mining`'s Reflow with `θ = 1`) adds no
//! connection that the O2O relationships do not already make. Its E2O relationships are dropped
//! as connections, so that the link is tested once, through the O2O relationships. The check
//! uses the relationships only, never the traces that are tested.

use std::collections::HashSet;

use process_mining::analysis::object_centric::reflow::{
    CellState, ReconstructionVia, ReflowOptions, ReflowResult, reflow,
};
use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess, slim_linked_ocel::SlimLinkedOCEL,
};

use super::classes::{ConnectionClass, ConnectionClasses};

/// A dropped `(activity, object type)` cell and what recomputes it
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedCell {
    pub activity: String,
    pub object_type: String,
    /// The object type at the same activity whose objects recompute the dropped ones
    pub from: String,
    /// The recorded O2O qualifiers, `->q` or `<-q` by direction
    pub via: Vec<String>,
}

/// The log without the dropped E2O relationships: same events and objects with the same
/// indices
pub(crate) struct Preprocessed {
    pub log: SlimLinkedOCEL,
    pub dropped: Vec<DroppedCell>,
}

/// Drop the cells whose E2O classes are all tested (not `structural`) and that are recomputed
/// through recorded O2O relationships from cells that stay. A candidate that is not is kept, and
/// the others are checked again, until every dropped cell is.
pub(crate) fn drop_implied(
    locel: &SlimLinkedOCEL,
    classes: &ConnectionClasses,
    structural: &[bool],
) -> Preprocessed {
    let activities: Vec<&str> = locel.get_ev_types().collect();
    let types: Vec<&str> = locel.get_ob_types().collect();
    let mut tested: HashSet<(usize, usize)> = HashSet::new();
    let mut untested: HashSet<(usize, usize)> = HashSet::new();
    for (c, class) in classes.classes.iter().enumerate() {
        if let ConnectionClass::E2O {
            ev_type, ob_type, ..
        } = *class
        {
            let set = if structural[c] {
                &mut untested
            } else {
                &mut tested
            };
            set.insert((ev_type, ob_type));
        }
    }
    let mut drop: HashSet<(String, String)> = tested
        .difference(&untested)
        .map(|&(a, t)| (activities[a].to_string(), types[t].to_string()))
        .collect();

    let base = reflow(
        locel,
        &ReflowOptions {
            theta: 1.0,
            ..Default::default()
        },
    );
    let layer = |drop: &HashSet<(String, String)>| -> ReflowResult {
        base.with_flow_layer(
            base.cells
                .iter()
                .filter(|c| !drop.contains(&(c.activity.clone(), c.object_type.clone())))
                .map(|c| (&c.activity, &c.object_type)),
        )
        .expect("every cell of the layer is recorded")
    };
    let recorded = |c: &&process_mining::analysis::object_centric::reflow::ReflowCell| {
        c.state == CellState::Implied
            && c.determined_by
                .as_ref()
                .is_some_and(|d| matches!(d.reconstruction.via, ReconstructionVia::Recorded { .. }))
    };
    // Keeping a cell can only make more cells determined, so this ends
    let result = loop {
        let r = layer(&drop);
        let failed: Vec<(String, String)> = r
            .cells
            .iter()
            .filter(|c| drop.contains(&(c.activity.clone(), c.object_type.clone())))
            .filter(|c| !recorded(c))
            .map(|c| (c.activity.clone(), c.object_type.clone()))
            .collect();
        if failed.is_empty() {
            break r;
        }
        for cell in failed {
            drop.remove(&cell);
        }
    };

    let dropped = result
        .cells
        .iter()
        .filter(|c| drop.contains(&(c.activity.clone(), c.object_type.clone())))
        .map(|c| {
            let det = c.determined_by.as_ref().expect("dropped cells are implied");
            let via = match &det.reconstruction.via {
                ReconstructionVia::Recorded { relations } => relations
                    .iter()
                    .map(|r| format!("{}{}", if r.reversed { "<-" } else { "->" }, r.qualifier))
                    .collect(),
                _ => unreachable!("dropped cells are recomputed through recorded relations"),
            };
            DroppedCell {
                activity: c.activity.clone(),
                object_type: c.object_type.clone(),
                from: det.from.clone(),
                via,
            }
        })
        .collect();
    Preprocessed {
        log: result.flow_log(locel),
        dropped,
    }
}
