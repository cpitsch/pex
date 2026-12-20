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

fn find(locel: &SlimLinkedOCEL, classes: &[RelationshipClass], name: &str) -> usize {
    classes
        .iter()
        .position(|c| c.describe(locel).starts_with(name))
        .unwrap_or_else(|| panic!("no class {name}"))
}

#[test]
fn shop_neighborhoods() {
    let locel = shop();
    let classes = RelationshipClasses::of(&locel);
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
        .filter(|&c| result.decisions[c] != Decision::Base)
        .map(|c| result.classes[c].describe(&locel))
        .collect();
    assert_eq!(tested.len(), 2, "{tested:?}");
    assert!(tested[0].starts_with("E2O (pick, employee"));
    assert!(tested[1].starts_with("O2O (order"));

    // One reference component per order with its items, one per customer
    assert_eq!(result.reference_components.len(), 5);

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
    assert_eq!(employee.delta, 0.2);
    assert!(!result.decisions.contains(&Decision::Cut));
    // Neither class has a testable result, so neither enters Holm's procedure
    assert_eq!(
        result
            .decisions
            .iter()
            .filter(|&&d| d == Decision::Untestable)
            .count(),
        2
    );
    assert!(result.p_values.iter().all(Option::is_none));
    assert_eq!(result.executions.len(), 1);
    // The employees (E2O class) and the orders and customers (O2O class)
    let joining = ids(&locel, &result.joining_objects);
    assert_eq!(joining.len(), 7);
    assert!(joining.iter().all(|id| !id.starts_with("item")));
}

/// The execution with an event that relates to `object`
fn execution_with<'a>(
    locel: &SlimLinkedOCEL,
    executions: &'a [ProcessExecution],
    object: &str,
) -> &'a ProcessExecution {
    executions
        .iter()
        .find(|ex| {
            ex.events()
                .iter()
                .any(|ev| ev.get_e2o(locel).any(|ob| ob.get_ob(locel).id == object))
        })
        .unwrap_or_else(|| panic!("no execution with an event of {object}"))
}

#[test]
fn objects_of_cut_relationships_join_as_leaves() {
    // Only the item and order classes connect: employees (E2O) and customers (O2O) are cut, but
    // still belong to the executions of the events and objects they relate to
    let locel = shop();
    let classes = RelationshipClasses::of(&locel);
    let keep: Vec<bool> = classes
        .classes
        .iter()
        .map(|c| {
            let name = c.describe(&locel);
            name.starts_with("E2O") && !name.contains("employee")
        })
        .collect();
    let (executions, _) = components(&locel, &classes, &keep);
    let o1 = execution_with(&locel, &executions, "order:o1");
    assert_eq!(
        ids(&locel, o1.objects()),
        [
            "customer:Carol",
            "employee:Alice",
            "employee:Bob",
            "item:i1",
            "item:i2",
            "order:o1"
        ]
    );
    let o3 = execution_with(&locel, &executions, "order:o3");
    assert_eq!(
        ids(&locel, o3.objects()),
        ["customer:Dave", "employee:Bob", "item:i5", "order:o3"]
    );
    // Carol keeps her own execution, which in turn contains her orders as leaves, and is also in
    // the one of o2
    let carol = execution_with(&locel, &executions, "customer:Carol");
    assert_eq!(
        ids(&locel, carol.objects()),
        ["customer:Carol", "order:o1", "order:o2"]
    );
    assert_eq!(carol.events().len(), 1);
    let o2 = execution_with(&locel, &executions, "order:o2");
    assert!(ids(&locel, o2.objects()).contains(&"customer:Carol".to_string()));
}

#[test]
fn objects_without_events_belong_to_their_component() {
    // The warehouse has no events and connects both orders through a kept O2O class
    let mut ocel: OCEL = process_mining::ocel![
        events:
        ("place", ["order:o1"]),
        ("place", ["order:o2"]),
        o2o:
    ];
    for order in &mut ocel.objects {
        order
            .relationships
            .push(OCELRelationship::new("warehouse:w", "stored in"));
    }
    ocel.objects.push(OCELObject {
        id: "warehouse:w".into(),
        object_type: "warehouse".into(),
        attributes: vec![],
        relationships: vec![],
    });
    ocel.object_types.push(OCELType {
        name: "warehouse".into(),
        attributes: vec![],
    });
    let locel: SlimLinkedOCEL = ocel.into();
    let classes = RelationshipClasses::of(&locel);
    let keep = vec![true; classes.len()];
    let (executions, _) = components(&locel, &classes, &keep);
    assert_eq!(executions.len(), 1);
    assert_eq!(
        ids(&locel, executions[0].objects()),
        ["order:o1", "order:o2", "warehouse:w"]
    );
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
        .filter(|&c| result.decisions[c] != Decision::Base)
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
    assert_eq!(decision, Decision::Cut, "{r:?}");
}

#[test]
fn influential_employees_are_kept() {
    let (decision, r) = employee_decision(true, 1);
    assert!(r.rho > 0.5, "{r:?}");
    assert_eq!(decision, Decision::Kept, "{r:?}");
}

/// [`warehouse`] where every `pick` event also names one shared site, which links all items and
/// all employees with each other; with `partial`, every other `pick` event also names a second
/// site
fn warehouse_with_site(seed: u64, partial: bool) -> OCEL {
    let mut ocel = warehouse(2000, 4, false, seed);
    let picks = ocel.events.iter_mut().filter(|ev| ev.event_type == "pick");
    for (i, ev) in picks.enumerate() {
        ev.relationships.push(OCELRelationship::new("s", "site"));
        if partial && i % 2 == 0 {
            ev.relationships.push(OCELRelationship::new("s2", "site"));
        }
    }
    let sites: &[&str] = if partial { &["s", "s2"] } else { &["s"] };
    ocel.objects.extend(sites.iter().map(|&id| OCELObject {
        id: id.into(),
        object_type: "site".into(),
        attributes: vec![],
        relationships: vec![],
    }));
    ocel.object_types.push(OCELType {
        name: "site".into(),
        attributes: vec![],
    });
    ocel
}

#[test]
fn a_site_linking_everything_is_context() {
    // The site class is implied for items and employees, so both abstain and it is cut without
    // a test; it also does not use up the baseline pairs of the employee class. Employees pick
    // items of several orders, so only with rows spanning several reference components can the
    // site be universal for them; with single-component rows the site class is untestable.
    let locel: SlimLinkedOCEL = warehouse_with_site(1, false).into();
    let cfg = Config {
        single_component_rows: false,
        ..Config::default()
    };
    let result = extract_by_statistical_test(&locel, &cfg);
    let site = find(&locel, &result.classes, "E2O (pick, site");
    assert_eq!(result.decisions[site], Decision::Context);
    assert!(
        result
            .results
            .iter()
            .filter(|r| r.class == site)
            .all(|r| r.implied)
    );
    assert_eq!(result.p_values[site], None);
    let employee = find(&locel, &result.classes, "E2O (pick, employee");
    assert_eq!(result.decisions[employee], Decision::Cut);
    assert_eq!(result.executions.len(), 2000);
}

#[test]
fn a_universal_site_that_also_links_other_objects_is_not_context() {
    // Site s1 links all items, which abstain; site s2 also links the two pallets, which span
    // several reference components and are not rows. The pallets are linked through an object
    // that is not universal, so the site class is not context but untestable.
    let locel: SlimLinkedOCEL = process_mining::ocel![
        events:
        ("place", ["item:i1"]),
        ("place", ["item:i2"]),
        ("place", ["item:i3"]),
        ("place", ["item:i4"]),
        ("pick", ["item:i1", "site:s1"]),
        ("pick", ["item:i2", "site:s1"]),
        ("pick", ["item:i3", "site:s1"]),
        ("pick", ["item:i4", "site:s1"]),
        ("load", ["item:i1", "pallet:p1"]),
        ("load", ["item:i2", "pallet:p1"]),
        ("load", ["item:i3", "pallet:p2"]),
        ("load", ["item:i4", "pallet:p2"]),
        ("pick", ["pallet:p1", "site:s2"]),
        ("pick", ["pallet:p2", "site:s2"]),
        o2o:
    ]
    .into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    let site = find(&locel, &result.classes, "E2O (pick, site");
    assert!(
        result
            .results
            .iter()
            .filter(|r| r.class == site)
            .all(|r| r.implied)
    );
    assert_eq!(result.decisions[site], Decision::Untestable);
}

#[test]
fn a_universal_site_beside_another_does_not_abstain() {
    // The second site links only half of the items, so the site class is tested on it alone;
    // its items are all linked with each other, which leaves no baseline pairs
    let locel: SlimLinkedOCEL = warehouse_with_site(1, true).into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    let site = find(&locel, &result.classes, "E2O (pick, site");
    assert_eq!(result.decisions[site], Decision::Untestable);
    let items = result
        .results
        .iter()
        .find(|r| r.class == site && locel.get_ob_types().nth(r.row_type) == Some("item"))
        .unwrap();
    assert!(!items.implied && !items.testable, "{items:?}");
    assert_eq!(items.n_used_pairs, 0.0, "{items:?}");
}

#[test]
fn cutting_splits_into_reference_components() {
    let locel: SlimLinkedOCEL = warehouse(400, 4, false, 2).into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    assert_eq!(result.reference_components.len(), 400);
    assert_eq!(result.executions, result.reference_components);
}

/// [`warehouse`] where every item is a product (O2O) and every `pick` event also names the
/// product of its item
fn warehouse_with_products(seed: u64) -> OCEL {
    let mut ocel = warehouse(400, 4, false, seed);
    let product = |i: usize| format!("p{}", i % 10);
    for ev in ocel.events.iter_mut().filter(|ev| ev.event_type == "pick") {
        let i: usize = ev.id["pick".len()..].parse().unwrap();
        ev.relationships
            .push(OCELRelationship::new(product(i), "product"));
    }
    for ob in ocel
        .objects
        .iter_mut()
        .filter(|ob| ob.object_type == "item")
    {
        let i: usize = ob.id[1..].parse().unwrap();
        ob.relationships
            .push(OCELRelationship::new(product(i), "is a"));
    }
    ocel.objects.extend((0..10).map(|p| OCELObject {
        id: format!("p{p}"),
        object_type: "product".into(),
        attributes: vec![],
        relationships: vec![],
    }));
    ocel.object_types.push(OCELType {
        name: "product".into(),
        attributes: vec![],
    });
    ocel
}

#[test]
fn products_follow_their_items() {
    let locel: SlimLinkedOCEL = warehouse_with_products(1).into();
    let describe = |result: &StatFounded| -> Vec<String> {
        result.classes.iter().map(|c| c.describe(&locel)).collect()
    };
    let cfg = Config {
        drop_redundant: false,
        ..Config::default()
    };
    let plain = extract_by_statistical_test(&locel, &cfg);
    assert!(
        describe(&plain)
            .iter()
            .any(|c| c.starts_with("E2O (pick, product"))
    );

    let result = extract_by_statistical_test(&locel, &Config::default());
    assert_eq!(result.redundant.len(), 1, "{:?}", result.redundant);
    let d = &result.redundant[0];
    assert_eq!(
        (
            d.activity.as_str(),
            d.qualifier.as_str(),
            d.object_type.as_str()
        ),
        ("pick", "product", "product")
    );
    assert_eq!(
        (d.from.as_str(), d.via.as_slice()),
        ("item", &["->is a".to_string()][..])
    );
    // The link is tested once, through the O2O relationship
    let classes = describe(&result);
    assert!(!classes.iter().any(|c| c.starts_with("E2O (pick, product")));
    assert!(
        classes
            .iter()
            .any(|c| c.starts_with("O2O (item, is a, product"))
    );
    // The products still belong to the executions of their pick events
    let p0 = locel.get_ob_by_id("p0").unwrap();
    assert!(result.executions.iter().any(|e| e.contains_object(p0)));
}

#[test]
fn only_the_recomputed_qualifier_is_dropped() {
    // Every pick also names a spare product, which no O2O relationship of the item gives
    let mut ocel = warehouse_with_products(1);
    for ev in ocel.events.iter_mut().filter(|ev| ev.event_type == "pick") {
        let i: usize = ev.id["pick".len()..].parse().unwrap();
        ev.relationships
            .push(OCELRelationship::new(format!("p{}", (i + 1) % 10), "spare"));
    }
    let locel: SlimLinkedOCEL = ocel.into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    let dropped: Vec<(&str, &str, &str)> = result
        .redundant
        .iter()
        .map(|d| {
            (
                d.activity.as_str(),
                d.qualifier.as_str(),
                d.object_type.as_str(),
            )
        })
        .collect();
    assert_eq!(dropped, [("pick", "product", "product")]);
    let classes: Vec<String> = result.classes.iter().map(|c| c.describe(&locel)).collect();
    assert!(
        classes
            .iter()
            .any(|c| c.starts_with("E2O (pick, spare, product"))
    );
    assert!(
        !classes
            .iter()
            .any(|c| c.starts_with("E2O (pick, product, product"))
    );
}

#[test]
fn a_source_that_is_not_a_base_dependency_drops_nothing() {
    // The products of a pick follow from its employee's O2O relationships, but the employee
    // class is tested itself, so it may be cut and cannot carry the link
    let mut ocel = warehouse(400, 4, false, 1);
    let mut product_of = std::collections::HashMap::new();
    for ev in ocel.events.iter_mut().filter(|ev| ev.event_type == "pick") {
        let employee = ev
            .relationships
            .iter()
            .find(|r| r.qualifier == "employee")
            .unwrap()
            .object_id
            .clone();
        let p = format!("p{}", employee[1..].parse::<usize>().unwrap() % 10);
        ev.relationships
            .push(OCELRelationship::new(p.clone(), "product"));
        product_of.insert(employee, p);
    }
    for ob in ocel
        .objects
        .iter_mut()
        .filter(|ob| ob.object_type == "employee")
    {
        let p = product_of[&ob.id].clone();
        ob.relationships.push(OCELRelationship::new(p, "handles"));
    }
    ocel.objects.extend((0..10).map(|p| OCELObject {
        id: format!("p{p}"),
        object_type: "product".into(),
        attributes: vec![],
        relationships: vec![],
    }));
    ocel.object_types.push(OCELType {
        name: "product".into(),
        attributes: vec![],
    });
    let locel: SlimLinkedOCEL = ocel.into();
    let result = extract_by_statistical_test(&locel, &Config::default());
    assert!(result.redundant.is_empty(), "{:?}", result.redundant);
}
