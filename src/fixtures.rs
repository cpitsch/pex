use process_mining::core::{
    chrono, event_data::object_centric::linked_ocel::slim_linked_ocel::SlimLinkedOCEL,
};

/// The loan application log from Table 1 of van Detten et al. The table lists the second-to-last
/// grant as `{a3, e1, s1, l2}`, but Figures 1 and 3 and the text have a3 denied and a4 granted, so
/// the fixture uses a4.
pub(crate) fn loan_log() -> SlimLinkedOCEL {
    process_mining::ocel![
        events:
        ("submit", ["application:a1", "system:s1"]),
        ("check",  ["application:a1", "employee:e1"]),
        ("submit", ["application:a2", "system:s1"]),
        ("deny",   ["application:a1", "employee:e1", "system:s1"]),
        ("submit", ["application:a3", "system:s1"]),
        ("check",  ["application:a2", "employee:e1"]),
        ("grant",  ["application:a2", "employee:e1", "system:s1", "loan:l1"]),
        ("check",  ["application:a3", "employee:e1"]),
        ("pay",    ["loan:l1", "payment:p1", "employee:e1", "employee:e2"]),
        ("deny",   ["application:a3", "employee:e1", "system:s1"]),
        ("submit", ["application:a4", "system:s1"]),
        ("pay",    ["loan:l1", "payment:p2", "employee:e1", "employee:e2"]),
        ("check",  ["application:a4", "employee:e1"]),
        ("grant",  ["application:a4", "employee:e1", "system:s1", "loan:l2"]),
        ("pay",    ["loan:l2", "payment:p3", "employee:e1", "employee:e3"]),
        ("pay",    ["loan:l2", "payment:p4", "employee:e1", "employee:e3"]),
        o2o:
    ]
    .into()
}
