//! Relationship classes and their neighborhoods

use std::collections::HashMap;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

/// A class of relationships (on the type level). All types are indices of
/// [`SlimLinkedOCEL::get_ev_types`], [`SlimLinkedOCEL::qualifiers`], and
/// [`SlimLinkedOCEL::get_ob_types`]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RelationshipClass {
    E2O {
        ev_type: usize,
        qualifier: usize,
        ob_type: usize,
    },
    O2O {
        source_type: usize,
        qualifier: usize,
        target_type: usize,
    },
}

impl RelationshipClass {
    /// Format as a human-readable string, e.g., `E2O (pick item, picked_by, employee)`
    pub fn describe(&self, locel: &SlimLinkedOCEL) -> String {
        let act = |i: usize| locel.get_ev_types().nth(i).unwrap_or("?").to_string();
        let ty = |i: usize| locel.get_ob_types().nth(i).unwrap_or("?").to_string();
        let q = |i: usize| locel.qualifiers()[i].clone();
        match *self {
            RelationshipClass::E2O {
                ev_type: activity,
                qualifier,
                ob_type,
            } => format!("E2O ({}, {}, {})", act(activity), q(qualifier), ty(ob_type)),
            RelationshipClass::O2O {
                source_type,
                qualifier,
                target_type,
            } => format!(
                "O2O ({}, {}, {})",
                ty(source_type),
                q(qualifier),
                ty(target_type)
            ),
        }
    }
}

/// The classes of a log
pub(crate) struct RelationshipClasses {
    pub classes: Vec<RelationshipClass>,
    classes_rev: HashMap<RelationshipClass, usize>,
}

impl RelationshipClasses {
    /// Extract all relationship classes of `locel`
    pub fn of(locel: &SlimLinkedOCEL) -> Self {
        let mut list = Vec::new();
        for ev in locel.get_all_evs() {
            let ev = ev.get_ev(locel);
            for &(q, ob) in &ev.relationships {
                list.push(RelationshipClass::E2O {
                    ev_type: ev.event_type,
                    qualifier: q.into_inner() as usize,
                    ob_type: ob.get_ob(locel).object_type,
                });
            }
        }
        for ob in locel.get_all_obs() {
            let ob = ob.get_ob(locel);
            for &(q, target) in &ob.relationships {
                list.push(RelationshipClass::O2O {
                    source_type: ob.object_type,
                    qualifier: q.into_inner() as usize,
                    target_type: target.get_ob(locel).object_type,
                });
            }
        }
        list.sort_unstable();
        list.dedup();
        let index = list.iter().enumerate().map(|(i, &c)| (c, i)).collect();
        RelationshipClasses {
            classes: list,
            classes_rev: index,
        }
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    /// The classes without those with `removed[c]`, in the same order
    pub fn without(&self, removed: &[bool]) -> Self {
        let list: Vec<RelationshipClass> = self
            .classes
            .iter()
            .zip(removed)
            .filter(|&(_, &r)| !r)
            .map(|(&c, _)| c)
            .collect();
        let index = list.iter().enumerate().map(|(i, &c)| (c, i)).collect();
        RelationshipClasses {
            classes: list,
            classes_rev: index,
        }
    }

    /// Position of the class of the E2O relationship `(ev, q, ob)`, if it is one of the classes
    pub fn of_e2o(&self, activity: usize, qualifier: usize, ob_type: usize) -> Option<usize> {
        self.classes_rev
            .get(&RelationshipClass::E2O {
                ev_type: activity,
                qualifier,
                ob_type,
            })
            .copied()
    }

    /// Position of the class of the O2O relationship `(ob, q, target)`, if it is one of the
    /// classes
    pub fn of_o2o(
        &self,
        source_type: usize,
        qualifier: usize,
        target_type: usize,
    ) -> Option<usize> {
        self.classes_rev
            .get(&RelationshipClass::O2O {
                source_type,
                qualifier,
                target_type,
            })
            .copied()
    }
}

/// The neighborhood `N_c(center)` of an object under a class: the objects that the class
/// attaches to it
pub(crate) struct Neighborhood {
    pub center: ObjectIndex,
    /// Sorted, without `center`
    pub members: Vec<ObjectIndex>,
    /// Number of events that the class relates to `center` (0 for O2O classes)
    pub n_events: usize,
}

/// The neighborhoods with at least two members of every class, indexed like `classes.list`.
/// Neighborhoods with fewer members link nothing and are left out. Relationships of the log whose
/// class is not one of `classes` connect nothing: their objects are no members of the event.
pub(crate) fn neighborhoods(
    locel: &SlimLinkedOCEL,
    classes: &RelationshipClasses,
) -> Vec<Vec<Neighborhood>> {
    // (center, event) per E2O relationship and (center, other object) per O2O relationship, in
    // both directions. `members_of[ev]`: the objects of `ev` through one of the classes.
    let mut e2o: Vec<Vec<(ObjectIndex, EventIndex)>> = vec![Vec::new(); classes.len()];
    let mut o2o: Vec<Vec<(ObjectIndex, ObjectIndex)>> = vec![Vec::new(); classes.len()];
    let mut members_of: Vec<Vec<ObjectIndex>> = Vec::with_capacity(locel.get_num_evs());
    for ev in locel.get_all_evs() {
        let data = ev.get_ev(locel);
        let mut members = Vec::new();
        for &(q, ob) in &data.relationships {
            let class = classes.of_e2o(
                data.event_type,
                q.into_inner() as usize,
                ob.get_ob(locel).object_type,
            );
            if let Some(c) = class {
                e2o[c].push((ob, ev));
                members.push(ob);
            }
        }
        members.sort_unstable();
        members.dedup();
        members_of.push(members);
    }
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            if target == ob {
                continue;
            }
            let class = classes.of_o2o(
                data.object_type,
                q.into_inner() as usize,
                target.get_ob(locel).object_type,
            );
            if let Some(c) = class {
                o2o[c].push((ob, target));
                o2o[c].push((target, ob));
            }
        }
    }

    let mut result = Vec::with_capacity(classes.len());
    for (mut e2o, mut o2o) in e2o.into_iter().zip(o2o) {
        let mut nbs = Vec::new();
        e2o.sort_unstable();
        e2o.dedup();
        for group in e2o.chunk_by(|a, b| a.0 == b.0) {
            let center = group[0].0;
            let mut members: Vec<ObjectIndex> = group
                .iter()
                .flat_map(|&(_, ev)| members_of[ev.into_inner() as usize].iter().copied())
                .filter(|&ob| ob != center)
                .collect();
            members.sort_unstable();
            members.dedup();
            if members.len() >= 2 {
                nbs.push(Neighborhood {
                    center,
                    members,
                    n_events: group.len(),
                });
            }
        }
        o2o.sort_unstable();
        o2o.dedup();
        for group in o2o.chunk_by(|a, b| a.0 == b.0) {
            if group.len() >= 2 {
                nbs.push(Neighborhood {
                    center: group[0].0,
                    members: group.iter().map(|&(_, other)| other).collect(),
                    n_events: 0,
                });
            }
        }
        result.push(nbs);
    }
    result
}

/// Whether every pair linked through these neighborhoods shares an event (method, Definition
/// "Base Dependencies"). `events_of[x]` are the events of object `x`, sorted.
pub(crate) fn is_base_dependency(nbs: &[Neighborhood], events_of: &[Vec<EventIndex>]) -> bool {
    let share = |x: ObjectIndex, y: ObjectIndex| {
        let (a, b) = (&events_of[ix(x)], &events_of[ix(y)]);
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            match a[i].cmp(&b[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => return true,
            }
        }
        false
    };
    nbs.iter().all(|nb| {
        // All members of a single event share it
        nb.n_events == 1
            || nb
                .members
                .iter()
                .enumerate()
                .all(|(i, &x)| nb.members[i + 1..].iter().all(|&y| share(x, y)))
    })
}

pub(crate) fn ix(ob: ObjectIndex) -> usize {
    ob.into_inner() as usize
}
