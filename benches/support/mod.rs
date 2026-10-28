use process_mining::core::chrono::{DateTime, FixedOffset, TimeZone, Utc};
use process_mining::core::event_data::object_centric::{
    OCEL, OCELEvent, OCELObject, OCELRelationship, OCELType,
};

fn ts(base_secs: i64, offset_secs: i64) -> DateTime<FixedOffset> {
    Utc.timestamp_opt(base_secs + offset_secs, 0)
        .unwrap()
        .fixed_offset()
}

/// Build a synthetic OCEL of `n_cases` independent "order" cases, each with
/// `items_per_case` item objects and a 3-event lifecycle (place/pick/ship).
///
/// When `shared_resource` is true, every event also touches one single
/// "employee" object shared across all cases, collapsing what would otherwise
/// be `n_cases` disjoint connected components into a single giant one — the
/// worst case connected-components extraction is meant to stress, and the
/// case leading-type extraction exists to avoid.
pub fn build(n_cases: usize, items_per_case: usize, shared_resource: bool) -> OCEL {
    let base = 1_700_000_000i64;
    let mut objects = Vec::new();
    let mut events = Vec::new();

    if shared_resource {
        objects.push(OCELObject {
            id: "employee-shared".to_string(),
            object_type: "employee".to_string(),
            attributes: vec![],
            relationships: vec![],
        });
    }

    for c in 0..n_cases {
        let order_id = format!("order-{c}");
        objects.push(OCELObject {
            id: order_id.clone(),
            object_type: "order".to_string(),
            attributes: vec![],
            relationships: vec![],
        });

        let item_ids: Vec<String> = (0..items_per_case)
            .map(|i| format!("item-{c}-{i}"))
            .collect();
        for item_id in &item_ids {
            objects.push(OCELObject {
                id: item_id.clone(),
                object_type: "item".to_string(),
                attributes: vec![],
                relationships: vec![],
            });
        }

        let mut rels: Vec<OCELRelationship> = item_ids
            .iter()
            .map(|id| OCELRelationship::new(id, "involves"))
            .collect();
        rels.push(OCELRelationship::new(&order_id, "involves"));
        if shared_resource {
            rels.push(OCELRelationship::new("employee-shared", "handles"));
        }

        let case_base = base + (c as i64) * 1000;
        events.push(OCELEvent::new(
            format!("place-{c}"),
            "place order",
            ts(case_base, 0),
            vec![],
            rels.clone(),
        ));
        events.push(OCELEvent::new(
            format!("pick-{c}"),
            "pick item",
            ts(case_base, 10),
            vec![],
            rels.clone(),
        ));
        events.push(OCELEvent::new(
            format!("ship-{c}"),
            "ship order",
            ts(case_base, 20),
            vec![],
            rels,
        ));
    }

    OCEL {
        event_types: vec![
            OCELType {
                name: "place order".to_string(),
                attributes: vec![],
            },
            OCELType {
                name: "pick item".to_string(),
                attributes: vec![],
            },
            OCELType {
                name: "ship order".to_string(),
                attributes: vec![],
            },
        ],
        object_types: vec![
            OCELType {
                name: "order".to_string(),
                attributes: vec![],
            },
            OCELType {
                name: "item".to_string(),
                attributes: vec![],
            },
            OCELType {
                name: "employee".to_string(),
                attributes: vec![],
            },
        ],
        events,
        objects,
    }
}
