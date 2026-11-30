// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use serde_json::json;

#[test]
fn catalog_and_native_arguments_are_bounded() {
    let tools = tools();
    assert!(
        tools
            .iter()
            .all(|t| t["inputSchema"]["additionalProperties"] == false)
    );
    let (path, body) = prepare_call(
        "erp_read_group",
        &json!({"model":"sale.order","domain":[],"groupby":["state"],"aggregates":["__count"]}),
    )
    .unwrap();
    assert_eq!(path, "/json/2/sale.order/formatted_read_group");
    let request = Request::new(
        "formatted_read_group",
        serde_json::from_slice(&body).unwrap(),
    )
    .unwrap();
    assert_eq!(request.requested["limit"], 40);
    for args in [
        json!({"fields":[]}),
        json!({"fields":["a.b"]}),
        json!({"fields":["name"],"limit":0}),
        json!({"fields":["name"],"context":{"allowed_company_ids":[1]}}),
        json!({"fields":["name"],"domain":[["name","any",[["id","=",1]]]]}),
        json!({"fields":["name"],"order":"secret.value desc"}),
    ] {
        assert!(Request::new("search_read", args).is_err());
    }
}

#[test]
fn mutation_admission_excludes_nested_and_server_control_values() {
    for args in [
        json!({"ids":[1],"vals":{"line_ids":[[0,0,{"name":"new"}]]}}),
        json!({"ids":[],"vals":{"name":"new"}}),
        json!({"ids":[1],"vals":{}}),
        json!({"ids":[1],"vals":{"name":"new"},"context":{"force_delete":true}}),
    ] {
        assert!(Request::new("write", args).is_err());
    }
    assert!(Request::new("create", json!({"vals_list":[{"name":"P"}]})).is_ok());
    assert!(Request::new("copy", json!({"ids":[1,2]})).is_err());
}

#[test]
fn name_lookup_uses_visible_scalar_name_and_real_audited_scope() {
    let (path, body) = prepare_call(
        "erp_name_search",
        &json!({"model":"res.partner","name":"North","domain":[["active","=",true]],"limit":7}),
    )
    .unwrap();
    assert_eq!(path, "/json/2/res.partner/search_read");
    let args: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        args,
        json!({"domain":[["active","=",true],["name","ilike","North"]],"fields":["id","name"],"limit":7})
    );
    assert!(
        prepare_call(
            "erp_read",
            &json!({"model":"res.partner/another","ids":[1],"fields":["name"]})
        )
        .is_err()
    );
}

#[test]
fn read_fields_and_form_projections_are_explicit_and_flat() {
    let req = Request::new(
        "search_read",
        json!({"fields":["name"],"domain":[["state","=","open"]],"order":"date asc"}),
    )
    .unwrap();
    assert_eq!(req.kwargs["load"], Value::Null);
    assert!(
        ["date", "id", "state", "name"]
            .iter()
            .all(|field| req.fields.contains(*field))
    );
    let req = Request::new(
        "onchange",
        json!({"field_names":["name"],"fields":["name"],"values":{"name":"A"}}),
    )
    .unwrap();
    assert_eq!(req.kwargs["fields_spec"], json!({"name":{}}));
    assert!(!req.kwargs.as_object().unwrap().contains_key("fields"));
}
