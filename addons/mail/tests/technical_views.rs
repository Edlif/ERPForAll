// SPDX-License-Identifier: MIT OR Apache-2.0
//! The one2many widget loads the comodel's list and form as independent views.
use roxmltree::Document;

#[test]
fn outgoing_history_exposes_readonly_attempts_in_both_subviews() {
    let xml = Document::parse(include_str!("../views/technical_views.xml")).unwrap();
    let arch = |id, model, kind| {
        let view = xml
            .descendants()
            .find(|node| node.attribute("id") == Some(id))
            .unwrap();
        assert!(view.children().any(|field| {
            field.attribute("name") == Some("model") && field.text() == Some(model)
        }));
        view.descendants()
            .find(|node| node.has_tag_name(kind))
            .unwrap()
    };
    let attempts = arch("outgoing_form", "mail.outgoing", "form")
        .descendants()
        .find(|field| field.has_tag_name("field") && field.attribute("name") == Some("attempt_ids"))
        .expect("outgoing message shows its attempt history");
    assert!(!attempts.children().any(|child| child.is_element()));
    assert!(matches!(
        attempts.attribute("readonly"),
        Some("1" | "True" | "true")
    ));
    for (id, kind) in [
        ("outgoing_attempt_list", "list"),
        ("outgoing_attempt_form", "form"),
    ] {
        let root = arch(id, "mail.outgoing.attempt", kind);
        for flag in ["create", "edit", "delete"] {
            assert!(
                matches!(root.attribute(flag), Some("0" | "False" | "false")),
                "{kind}: {flag}"
            );
        }
        let fields: Vec<_> = root
            .descendants()
            .filter(|node| node.has_tag_name("field"))
            .filter_map(|node| node.attribute("name"))
            .collect();
        for name in ["started", "job_uuid", "attempt", "outcome", "detail"] {
            assert!(fields.contains(&name), "{kind} omits {name}");
        }
    }
}
