use process_mining::core::chrono;
use process_mining::core::chrono::{DateTime, Duration, FixedOffset, TimeZone, Utc};
use process_mining::core::event_data::object_centric::{
    OCEL, OCELEvent, OCELObject, OCELRelationship, OCELType,
};

use super::*;

/// The running example of the method: customers register, place orders of items, employees
/// pick the items, and orders relate to their customer (O2O)
fn shop() -> SlimLinkedOCEL {
    process_mining::ocel![
        events:
        ("register", ["customer:Carol"]),
        ("register", ["customer:Dave"]),
        ("place", ["order:o1", "item:i1", "item:i2"]),
        ("place", ["order:o2", "item:i3", "item:i4"]),
        ("place", ["order:o3", "item:i5"]),
        ("pick", ["item:i1", "employee:Alice"]),
        ("pick", ["item:i2", "employee:Bob"]),
        ("pick", ["item:i3", "employee:Alice"]),
        ("pick", ["item:i4", "employee:Bob"]),
        ("pick", ["item:i5", "employee:Bob"]),
        o2o:
        ("order:o1", "customer:Carol"),
        ("order:o2", "customer:Carol"),
        ("order:o3", "customer:Dave")
    ]
    .into()
}

fn ids(locel: &SlimLinkedOCEL, obs: &[ObjectIndex]) -> Vec<String> {
    let mut ids: Vec<String> = obs.iter().map(|ob| ob.get_ob(locel).id.clone()).collect();
    ids.sort();
    ids
}

fn find(locel: &SlimLinkedOCEL, classes: &[ConnectionClass], name: &str) -> usize {
    classes
        .iter()
        .position(|c| c.describe(locel).starts_with(name))
        .unwrap_or_else(|| panic!("no class {name}"))
}

#[test]
fn shop_neighborhoods() {
    let locel = shop();
    let classes = ConnectionClasses::of(&locel);
    assert_eq!(classes.len(), 6);
    let nbs = neighborhoods(&locel, &classes);
    let pick = find(&locel, &classes.classes, "E2O (pick, employee");
    let mut by_center: Vec<(String, Vec<String>)> = nbs[pick]
        .iter()
        .map(|nb| {
            (
                nb.center.get_ob(&locel).id.clone(),
                ids(&locel, &nb.members),
            )
        })
        .collect();
    by_center.sort();
    assert_eq!(
        by_center,
        [
            (
                "employee:Alice".to_string(),
                vec!["item:i1".to_string(), "item:i3".into()]
            ),
            (
                "employee:Bob".to_string(),
                vec!["item:i2".into(), "item:i4".into(), "item:i5".into()]
            ),
        ]
    );
    let customer = find(&locel, &classes.classes, "O2O (order");
    assert_eq!(nbs[customer].len(), 1);
    assert_eq!(
        ids(&locel, &nbs[customer][0].members),
        ["order:o1", "order:o2"]
    );
}

#[test]
fn shop_structure_and_decisions() {
    let locel = shop();
    let result = extract_by_statistical_test(&locel, &Config::default());
    let tested: Vec<String> = (0..result.classes.len())
        .filter(|&c| result.decisions[c] != Decision::Structural)
        .map(|c| result.classes[c].describe(&locel))
        .collect();
    assert_eq!(tested.len(), 2, "{tested:?}");
    assert!(tested[0].starts_with("E2O (pick, employee"));
    assert!(tested[1].starts_with("O2O (order"));

    // One unit per order with its items, one per customer
    assert_eq!(result.reference_units.len(), 5);

    // Employee class: two linking objects, and all items have the same trace. Customer class: no
    // baseline pair.
    assert!(
        result
            .results
            .iter()
            .all(|r| !r.testable && r.p_value == 1.0)
    );
    let employee = &result.results[0];
    assert_eq!(employee.n_groups, 2);
    assert_eq!((employee.n_test_pairs, employee.n_baseline_pairs), (4.0, 4));
    assert_eq!((employee.t, employee.t0), (0.0, 0.0));
    let customer = &result.results[1];
    assert_eq!((customer.n_test_pairs, customer.n_used_pairs), (1.0, 0.0));
    assert!((employee.m_bar - 2.6).abs() < 1e-12);
    assert!((employee.delta - 0.1 / 1.6).abs() < 1e-12);
    assert!(!result.decisions.contains(&Decision::Cut));
    // Neither class has a testable result, so neither enters Holm's procedure
    assert_eq!(
        result.decisions.iter().filter(|&&d| d == Decision::Untestable).count(),
        2
    );
    assert!(result.p_values.iter().all(Option::is_none));
    assert_eq!(result.executions.len(), 1);
    // The employees (E2O class) and the orders and customers (O2O class)
    let joining = ids(&locel, &result.joining_objects);
    assert_eq!(joining.len(), 7);
    assert!(joining.iter().all(|id| !id.starts_with("item")));
}

#[test]
fn holm_steps_down() {
    let p = [Some(0.01), None, Some(0.04), Some(0.02), Some(0.5)];
    assert_eq!(holm(&p, 0.05), [true, false, false, false, false]);
    let p = [Some(0.01), Some(0.012), Some(0.02)];
    assert_eq!(holm(&p, 0.05), [true, true, true]);
}

const VARIANTS: [&[&str]; 6] = [
    &["a"],
    &["a", "b"],
    &["a", "b", "c"],
    &["b", "c"],
    &["c", "a", "b", "c"],
    &["b"],
];

/// Orders of 4 items (one `place` event each), every item with a trace, and employees who
/// `pick` `per_employee` items each, in random order. The trace of an item is drawn at random,
/// or, with `by_employee`, set by its employee.
fn warehouse(n_employees: usize, per_employee: usize, by_employee: bool, seed: u64) -> OCEL {
    let mut rng = equivalence_rng(seed);
    let n = n_employees * per_employee;
    let start = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
    let mut clock = 0;
    let mut time = || -> DateTime<FixedOffset> {
        clock += 1;
        (start + Duration::seconds(clock)).into()
    };
    let rel = |id: String, q: &str| OCELRelationship::new(id, q);
    let mut events = Vec::new();
    for o in 0..n / 4 {
        let mut rels = vec![rel(format!("o{o}"), "order")];
        rels.extend((4 * o..4 * o + 4).map(|i| rel(format!("i{i}"), "item")));
        events.push(OCELEvent::new(
            format!("place{o}"),
            "place",
            time(),
            vec![],
            rels,
        ));
    }
    let mut items: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        items.swap(i, rng(i + 1));
    }
    let mut trace = vec![0; n];
    for (e, assigned) in items.chunks(per_employee).enumerate() {
        let own = rng(VARIANTS.len());
        for &i in assigned {
            trace[i] = if by_employee {
                own
            } else {
                rng(VARIANTS.len())
            };
            let rels = vec![
                rel(format!("w{e}"), "employee"),
                rel(format!("i{i}"), "item"),
            ];
            events.push(OCELEvent::new(
                format!("pick{i}"),
                "pick",
                time(),
                vec![],
                rels,
            ));
        }
    }
    for (i, &v) in trace.iter().enumerate() {
        for (k, a) in VARIANTS[v].iter().enumerate() {
            let rels = vec![rel(format!("i{i}"), "item")];
            events.push(OCELEvent::new(
                format!("e{i}_{k}"),
                *a,
                time(),
                vec![],
                rels,
            ));
        }
    }
    let object = |id: String, ty: &str| OCELObject {
        id,
        object_type: ty.into(),
        attributes: vec![],
        relationships: vec![],
    };
    let mut objects: Vec<OCELObject> = Vec::new();
    objects.extend((0..n / 4).map(|o| object(format!("o{o}"), "order")));
    objects.extend((0..n).map(|i| object(format!("i{i}"), "item")));
    objects.extend((0..n_employees).map(|e| object(format!("w{e}"), "employee")));
    let ty = |name: &str| OCELType {
        name: name.into(),
        attributes: vec![],
    };
    OCEL {
        event_types: ["place", "pick", "a", "b", "c"].map(ty).to_vec(),
        object_types: ["order", "item", "employee"].map(ty).to_vec(),
        events,
        objects,
    }
}

/// `rng(n)`: a pseudo-random number below `n`
fn equivalence_rng(seed: u64) -> impl FnMut(usize) -> usize {
    let mut state = seed;
    move |n| {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

fn employee_decision(by_employee: bool, seed: u64) -> (Decision, TestResult) {
    let locel: SlimLinkedOCEL = warehouse(2000, 4, by_employee, seed).into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    let c = find(&locel, &result.classes, "E2O (pick, employee");
    let tested: Vec<usize> = (0..result.classes.len())
        .filter(|&c| result.decisions[c] != Decision::Structural)
        .collect();
    assert_eq!(tested, [c], "only the employee class is tested");
    let r = result
        .results
        .iter()
        .find(|r| r.class == c)
        .unwrap()
        .clone();
    (result.decisions[c], r)
}

#[test]
fn random_employees_are_cut() {
    let (decision, r) = employee_decision(false, 1);
    assert!(r.testable, "{r:?}");
    assert_eq!(r.n_groups, 2000);
    assert!((r.m_bar - 4.0).abs() < 1e-12);
    assert_eq!(decision, Decision::Cut, "{r:?}");
}

#[test]
fn influential_employees_are_kept() {
    let (decision, r) = employee_decision(true, 1);
    assert!(r.rho > 0.5, "{r:?}");
    assert_eq!(decision, Decision::Kept, "{r:?}");
}

#[test]
fn cutting_splits_into_reference_units() {
    let locel: SlimLinkedOCEL = warehouse(400, 4, false, 2).into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    assert_eq!(result.reference_units.len(), 400);
    assert_eq!(result.executions, result.reference_units);
}
