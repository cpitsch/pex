//! Traces and their distance (control-flow perspective, method Section "Effect and margin").

use std::collections::HashMap;

use process_mining::core::event_data::object_centric::linked_ocel::{
    LinkedOCELAccess,
    slim_linked_ocel::{ObjectIndex, SlimLinkedOCEL},
};

/// The trace of every object, deduplicated
pub(crate) struct Traces {
    trace_of: Vec<u32>,
    traces: Vec<Vec<usize>>,
}

/// Distances between traces, memoized per instance so that parallel workers each have their own
pub(crate) struct Distances<'a> {
    traces: &'a Traces,
    memo: HashMap<(u32, u32), f64>,
}

impl Traces {
    /// The trace `σ(x)` of every object: the activities of its events, ordered by
    /// `(timestamp, event index)`
    pub fn of(locel: &SlimLinkedOCEL) -> Self {
        let mut ids: HashMap<Vec<usize>, u32> = HashMap::new();
        let mut traces = Vec::new();
        let mut trace_of = Vec::with_capacity(locel.get_num_obs());
        let mut events = Vec::new();
        for ob in locel.get_all_obs() {
            events.clear();
            events.extend(ob.get_e2o_rev(locel).copied());
            events.sort_by_key(|&ev| (locel.get_ev_time(ev), ev));
            let trace: Vec<usize> = events
                .iter()
                .map(|ev| ev.get_ev(locel).event_type)
                .collect();
            let id = *ids.entry(trace).or_insert_with_key(|trace| {
                traces.push(trace.clone());
                traces.len() as u32 - 1
            });
            trace_of.push(id);
        }
        Traces { trace_of, traces }
    }

    /// A distance function with an empty memo
    pub fn distances(&self) -> Distances<'_> {
        Distances {
            traces: self,
            memo: HashMap::new(),
        }
    }
}

impl Distances<'_> {
    /// `d(σ(x), σ(y))`: Levenshtein distance divided by the length of the longer trace
    pub fn distance(&mut self, x: ObjectIndex, y: ObjectIndex) -> f64 {
        let (a, b) = (
            self.traces.trace_of[x.into_inner() as usize],
            self.traces.trace_of[y.into_inner() as usize],
        );
        if a == b {
            return 0.0;
        }
        let traces = &self.traces.traces;
        *self
            .memo
            .entry((a.min(b), a.max(b)))
            .or_insert_with(|| normalized_levenshtein(&traces[a as usize], &traces[b as usize]))
    }
}

fn levenshtein(a: &[usize], b: &[usize]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(x != y);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Levenshtein distance divided by the longer length; 0 if both are empty
fn normalized_levenshtein(a: &[usize], b: &[usize]) -> f64 {
    match a.len().max(b.len()) {
        0 => 0.0,
        n => levenshtein(a, b) as f64 / n as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levenshtein_examples() {
        assert_eq!(levenshtein(&[1, 2, 3], &[1, 2, 3]), 0);
        assert_eq!(levenshtein(&[1, 2, 3], &[1, 3]), 1);
        assert_eq!(levenshtein(&[], &[1, 2]), 2);
        assert_eq!(levenshtein(&[1, 2], &[2, 1]), 2);
        assert_eq!(normalized_levenshtein(&[1, 2, 3, 4], &[1, 3]), 0.5);
        assert_eq!(normalized_levenshtein(&[], &[]), 0.0);
    }
}
