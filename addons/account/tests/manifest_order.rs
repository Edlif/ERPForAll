// SPDX-License-Identifier: MIT OR Apache-2.0
//! The accounting data files and their manifest load order.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

#[test]
fn data_list_order_security_first_access_last() {
    let manifest: toml::Table = include_str!("../manifest.toml").parse().unwrap();
    let data: Vec<&str> = manifest["data"]
        .as_array()
        .expect("data is a list")
        .iter()
        .map(|v| v.as_str().expect("data entries are strings"))
        .collect();
    if let Some(i) = data
        .iter()
        .position(|f| *f == "security/account_security.xml")
    {
        assert_eq!(
            i, 0,
            "security/account_security.xml must be first: {data:?}"
        );
    }
    if let Some(i) = data.iter().position(|f| *f == "security/ir.access.csv") {
        assert_eq!(
            i,
            data.len() - 1,
            "security/ir.access.csv must be last: {data:?}"
        );
    }
}

/// Demo files sit under `demo/`, are listed only in `demo` (never in `data`) and exist on disk.
#[test]
fn demo_files_are_listed_apart_from_data() {
    let manifest: toml::Table = include_str!("../manifest.toml").parse().unwrap();
    let list = |key: &str| -> Vec<String> {
        manifest[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key} is a list"))
            .iter()
            .map(|v| v.as_str().expect("entries are strings").to_owned())
            .collect()
    };
    let (data, demo) = (list("data"), list("demo"));
    assert!(!demo.is_empty(), "account ships demo files");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in &demo {
        assert!(file.starts_with("demo/"), "{file} is not under demo/");
        assert!(!data.contains(file), "{file} is listed in data too");
        assert!(root.join(file).is_file(), "{file} does not exist");
    }
    assert!(
        data.iter().all(|f| !f.starts_with("demo/")),
        "a demo file is listed in data: {data:?}"
    );
}

#[test]
fn journal_payment_method_lines_open_the_payment_method_detail() {
    let manifest: toml::Table = include_str!("../manifest.toml").parse().unwrap();
    assert!(
        manifest["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry.as_str() == Some("views/account_payment_views.xml"))
    );

    let xml = include_str!("../views/account_payment_views.xml");
    let (_, detail) = xml
        .split_once(r#"<record id="view_account_payment_method_form" model="ir.ui.view">"#)
        .expect("payment method detail view");
    let (detail, _) = detail.split_once("</record>").unwrap();
    assert!(detail.contains(r#"<field name="model">account.payment.method</field>"#));
    assert!(detail.contains(r#"<form string="Payment Method" edit_mode="read">"#));
    for field in ["name", "code", "payment_type"] {
        assert!(detail.contains(&format!(r#"<field name="{field}"/>"#)));
    }

    let (_, line) = xml
        .split_once(r#"<record id="view_account_payment_method_line_form" model="ir.ui.view">"#)
        .expect("journal payment method line form");
    let (line, _) = line.split_once("</record>").unwrap();
    assert!(line.contains(r#"<field name="payment_method_id"/>"#));
}
