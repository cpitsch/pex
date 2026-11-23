//! Dropping redundant E2O classes before testing. An E2O class `(a, q, t)` is redundant if, at
//! every `a`-event, its `t`-objects are exactly the `t`-objects that a fixed set of O2O classes
//! reaches from the event's `t'`-objects of a structural class `(a, q', t')`. The O2O classes
//! already make every connection that the class makes, so it is dropped as a connection and the
//! link is tested once, through the O2O classes. The structural class stays, so nothing that a
//! dropped class relies on is dropped itself. The check uses the relationships only, never the
//! traces that are tested.

use std::collections::{BTreeSet, HashMap};

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{EventIndex, ObjectIndex, SlimLinkedOCEL},
};

use super::classes::{ConnectionClass, ConnectionClasses};

/// A dropped E2O class and what recomputes it
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedClass {
    pub activity: String,
    pub qualifier: String,
    pub object_type: String,
    /// The object type at the same events whose objects recompute the dropped ones
    pub from: String,
    /// The O2O qualifiers, `->q` (from `from` to `object_type`) or `<-q` (the reverse)
    pub via: Vec<String>,
}

/// An O2O class read from type `t'` to type `t`: `targets[x]` are the `t`-objects it reaches
/// from the `t'`-object `x`
struct Step<'a> {
    qualifier: usize,
    reversed: bool,
    targets: &'a HashMap<ObjectIndex, Vec<ObjectIndex>>,
}

impl Step<'_> {
    fn image<'s>(&'s self, sources: &'s [ObjectIndex]) -> impl Iterator<Item = ObjectIndex> + 's {
        sources
            .iter()
            .flat_map(move |x| self.targets.get(x).into_iter().flatten().copied())
    }
}

/// The redundant E2O classes, indexed like `classes`, and a description of each. `structural`
/// is indexed like `classes`.
pub(crate) fn redundant(
    locel: &SlimLinkedOCEL,
    classes: &ConnectionClasses,
    structural: &[bool],
) -> (Vec<bool>, Vec<DroppedClass>) {
    let type_of = |ob: ObjectIndex| ob.get_ob(locel).object_type;
    let n_acts = locel.get_ev_types().count();
    let mut events_of_act: Vec<Vec<EventIndex>> = vec![Vec::new(); n_acts];
    for ev in locel.get_all_evs() {
        events_of_act[ev.get_ev(locel).event_type].push(ev);
    }

    // Per O2O class, the targets of every source (forward) and the sources of every target
    // (reversed)
    let n = classes.len();
    let mut forward: Vec<HashMap<ObjectIndex, Vec<ObjectIndex>>> = vec![HashMap::new(); n];
    let mut backward: Vec<HashMap<ObjectIndex, Vec<ObjectIndex>>> = vec![HashMap::new(); n];
    for ob in locel.get_all_obs() {
        let data = ob.get_ob(locel);
        for &(q, target) in &data.relationships {
            let k = classes
                .of_o2o(data.object_type, q.into_inner() as usize, type_of(target))
                .expect("every O2O class is a class");
            forward[k].entry(ob).or_default().push(target);
            backward[k].entry(target).or_default().push(ob);
        }
    }
    // The O2O classes from type `t'` to type `t`, read in either direction
    let steps = |from: usize, to: usize| -> Vec<Step<'_>> {
        let mut steps = Vec::new();
        for (k, class) in classes.classes.iter().enumerate() {
            if let ConnectionClass::O2O {
                source_type,
                qualifier,
                target_type,
            } = *class
            {
                if (source_type, target_type) == (from, to) {
                    steps.push(Step {
                        qualifier,
                        reversed: false,
                        targets: &forward[k],
                    });
                }
                if (source_type, target_type) == (to, from) {
                    steps.push(Step {
                        qualifier,
                        reversed: true,
                        targets: &backward[k],
                    });
                }
            }
        }
        steps
    };

    let activities: Vec<&str> = locel.get_ev_types().collect();
    let types: Vec<&str> = locel.get_ob_types().collect();
    let mut removed = vec![false; n];
    let mut dropped = Vec::new();
    for (c, class) in classes.classes.iter().enumerate() {
        let ConnectionClass::E2O {
            ev_type: a,
            qualifier: q,
            ob_type: t,
        } = *class
        else {
            continue;
        };
        if structural[c] {
            continue;
        }
        let events = &events_of_act[a];
        // The objects of type `t` that the class relates to each event
        let recomputed: Vec<Vec<ObjectIndex>> = events
            .iter()
            .map(|ev| objects(locel, *ev, |q2, ob| q2 == q && type_of(ob) == t))
            .collect();
        // Sources: the types with a structural class at the activity
        let sources: BTreeSet<usize> = classes
            .classes
            .iter()
            .enumerate()
            .filter_map(|(k, other)| match *other {
                ConnectionClass::E2O {
                    ev_type, ob_type, ..
                } if ev_type == a && ob_type != t && structural[k] => Some(ob_type),
                _ => None,
            })
            .collect();
        for from in sources {
            // The objects of type `from` that a structural class relates to each event
            let given: Vec<Vec<ObjectIndex>> = events
                .iter()
                .map(|ev| {
                    let data = ev.get_ev(locel);
                    objects(locel, *ev, |q2, ob| {
                        type_of(ob) == from
                            && classes
                                .of_e2o(data.event_type, q2, from)
                                .is_some_and(|k| structural[k])
                    })
                })
                .collect();
            // A step may only reach objects of the event, at every event
            let admissible: Vec<Step<'_>> = steps(from, t)
                .into_iter()
                .filter(|s| {
                    given
                        .iter()
                        .zip(&recomputed)
                        .all(|(g, r)| s.image(g).all(|y| r.binary_search(&y).is_ok()))
                })
                .collect();
            if admissible.is_empty() {
                continue;
            }
            let exact = given.iter().zip(&recomputed).all(|(g, r)| {
                let mut image: Vec<ObjectIndex> =
                    admissible.iter().flat_map(|s| s.image(g)).collect();
                image.sort_unstable();
                image.dedup();
                &image == r
            });
            if exact {
                removed[c] = true;
                dropped.push(DroppedClass {
                    activity: activities[a].to_string(),
                    qualifier: locel.qualifiers()[q].clone(),
                    object_type: types[t].to_string(),
                    from: types[from].to_string(),
                    via: admissible
                        .iter()
                        .map(|s| {
                            let dir = if s.reversed { "<-" } else { "->" };
                            format!("{dir}{}", locel.qualifiers()[s.qualifier])
                        })
                        .collect(),
                });
                break;
            }
        }
    }
    (removed, dropped)
}

/// The objects of the E2O relationships `(ev, q, ob)` with `keep(q, ob)`, sorted and without
/// duplicates
fn objects(
    locel: &SlimLinkedOCEL,
    ev: EventIndex,
    mut keep: impl FnMut(usize, ObjectIndex) -> bool,
) -> Vec<ObjectIndex> {
    let mut obs: Vec<ObjectIndex> = ev
        .get_ev(locel)
        .relationships
        .iter()
        .filter(|&&(q, ob)| keep(q.into_inner() as usize, ob))
        .map(|&(_, ob)| ob)
        .collect();
    obs.sort_unstable();
    obs.dedup();
    obs
}
