// SPDX-License-Identifier: MIT OR Apache-2.0
//! Public JSON-2 role matrix for the mail records exposed alongside service-managed private data.
use super::{
    AUTHENTICATED, Mail, MultiuserFixture, NO_RECORD, Subject, USERS, denied, probes, run, success,
};
use serde_json::{Value, json};

pub const MODELS: &[&str] = &[
    "discuss.channel",
    "discuss.channel.member",
    "mail.document.preview",
    "mail.document.template",
    "mail.external.compose",
    "mail.notification",
    "mail.outgoing",
    "mail.outgoing.attempt",
    "mail.smtp.relay",
];

fn id(f: &MultiuserFixture<'_>, who: Subject, model: &str, vals: Value) -> i64 {
    success(&f.rpc(who, model, "create", json!({"vals_list":[vals]})))[0]
        .as_i64()
        .unwrap()
}

fn reads(f: &MultiuserFixture<'_>, who: Subject, model: &str, record: i64, visible: bool) {
    let domain = json!([["id", "=", record]]);
    let expected = u8::from(visible);
    assert_eq!(
        success(&f.rpc(who, model, "search_count", json!({"domain":domain}))),
        expected,
        "{model}/search_count"
    );
    assert_eq!(
        success(&f.rpc(who, model, "search", json!({"domain":domain}))),
        if visible { json!([record]) } else { json!([]) },
        "{model}/search"
    );
    // The intrinsic id is known before a fetch. Include stored data so a missing
    // service-issued row must go through the actual read path.
    let stored = match model {
        "mail.notification" | "mail.outgoing" => "state",
        "mail.outgoing.attempt" => "outcome",
        "mail.document.preview" => "filename",
        "mail.external.compose" => "subject",
        "discuss.channel.member" => "is_owner",
        _ => "name",
    };
    let read = json!({"ids":[record],"fields":["id",stored]});
    if visible {
        assert_eq!(
            success(&f.rpc(who, model, "read", read))[0]["id"],
            record,
            "{model}/read"
        );
    } else if record == NO_RECORD {
        assert_eq!(
            success(&f.rpc(who, model, "read", read)),
            json!([]),
            "{model}/read missing"
        );
    } else {
        denied(f, who, model, "read", read);
    }
}

fn immutable(f: &MultiuserFixture<'_>, who: Subject, model: &str, record: i64) {
    for (method, body) in probes(record, json!({})).into_iter().skip(3) {
        denied(f, who, model, method, body);
    }
}

#[test]
fn memberships_and_external_email_drafts_belong_to_their_users() {
    run(|f| {
        let mail = Mail::new(f);
        let channel = "discuss.channel";
        let member = "discuss.channel.member";
        let compose = "mail.external.compose";
        let mut records = Vec::new();
        for who in AUTHENTICATED {
            let channel_id=success(&f.rpc(who,channel,"conversation_create",json!({"name":"Private matrix group","channel_type":"group","context":{"allowed_company_ids":[f.user(who).company]}}))).as_i64().unwrap();
            let membership = success(&f.rpc(
                who,
                member,
                "search",
                json!({"domain":[["channel_id","=",channel_id],["user_id","=",f.user(who).id]]}),
            ))[0]
                .as_i64()
                .unwrap();
            let draft = id(
                f,
                who,
                compose,
                json!({"model":"product.template","res_id":mail.shared,"subject":"Fixture","body":"Fixture"}),
            );
            records.push((who, channel_id, membership, draft));
        }
        for &(owner, channel_id, membership, draft) in &records {
            for who in AUTHENTICATED {
                reads(f, who, channel, channel_id, who == owner);
                reads(f, who, member, membership, who == owner);
                reads(f, who, compose, draft, who == owner);
                immutable(f, who, channel, channel_id);
                immutable(f, who, member, membership);
                let change = json!({"ids":[draft],"vals":{"subject":"Edited"}});
                if who == owner {
                    success(&f.rpc(who, compose, "write", change));
                } else {
                    denied(f, who, compose, "write", change);
                    denied(f, who, compose, "unlink", json!({"ids":[draft]}));
                }
            }
        }
        for (who, _, _, draft) in records {
            success(&f.rpc(who, compose, "unlink", json!({"ids":[draft]})));
        }
    });
}

#[test]
fn internal_email_templates_and_company_routing_require_the_correct_roles() {
    run(|f| {
        let admin = Subject::Admin;
        let template = "mail.document.template";
        let relay = "mail.smtp.relay";
        let template_values = json!({"name":"Mail fixture","code":"matrix.mail","subject":"Fixture","body":"Fixture"});
        let relay_values = json!({"name":"Fixture relay","company_id":f.user(admin).company,"profile":"matrix","sender":"test@example.invalid"});
        let template_id = id(f, admin, template, template_values.clone());
        let relay_id = id(f, admin, relay, relay_values.clone());
        for who in AUTHENTICATED {
            reads(f, who, template, template_id, true);
            if who == admin {
                reads(f, who, relay, relay_id, true);
                for (model, row) in [(template, template_id), (relay, relay_id)] {
                    success(&f.rpc(
                        who,
                        model,
                        "write",
                        json!({"ids":[row],"vals":{"name":"Updated fixture"}}),
                    ));
                }
            } else {
                for (method, body) in probes(relay_id, relay_values.clone()) {
                    denied(f, who, relay, method, body);
                }
                for (method, body) in probes(template_id, template_values.clone())
                    .into_iter()
                    .skip(3)
                {
                    denied(f, who, template, method, body);
                }
            }
        }
        for (model, row) in [(template, template_id), (relay, relay_id)] {
            success(&f.rpc(admin, model, "unlink", json!({"ids":[row]})));
        }
    });
}

#[test]
fn queued_deliveries_are_read_only_to_settings_and_previews_have_no_generic_writer() {
    run(|f| {
        for model in [
            "mail.notification",
            "mail.outgoing",
            "mail.outgoing.attempt",
        ] {
            reads(f, Subject::Admin, model, NO_RECORD, false);
            immutable(f, Subject::Admin, model, NO_RECORD);
            for who in USERS {
                for (method, body) in probes(NO_RECORD, json!({})) {
                    denied(f, who, model, method, body);
                }
            }
        }
        for who in AUTHENTICATED {
            reads(f, who, "mail.document.preview", NO_RECORD, false);
            immutable(f, who, "mail.document.preview", NO_RECORD);
        }
    });
}
