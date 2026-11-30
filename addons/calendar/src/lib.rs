// SPDX-License-Identifier: MIT OR Apache-2.0
//! Calendar appointments, bounded recurring meetings, invitations and availability.
use erp_sdk::client_actions::ClientActionDecl;
use erp_sdk::prelude::*;

erp_sdk::addon!(name = "calendar", depends = ["base", "web", "mail"]);
mod agenda;
mod conflicts;
mod meetings;
mod models;
use models::Event;

fn actions() -> Result<Vec<ClientActionDecl>> {
    Ok(vec![ClientActionDecl::new(
        "calendar.agenda",
        "Calendar",
        |env, tx, params| {
            Box::pin(async move {
                if !params.is_empty() || !tx.has_group(env, "base.group_user").await? {
                    return Err(Error::access("Sign in as an internal calendar user."));
                }
                Ok(Default::default())
            })
        },
    )?])
}
erp_sdk::client_action_declarations!(actions);

async fn company(tx: &mut Transaction, env: &Env) -> Result<i64> {
    tx.flush().await?;
    if !tx.has_group(env, "base.group_user").await? {
        return Err(Error::access("Sign in as an internal calendar user."));
    }
    tx.companies(env)
        .await?
        .first()
        .map(|c| c.get())
        .ok_or_else(|| Error::access("Select an active company."))
}
fn output(v: erp_sdk::serde_json::Value) -> Value {
    Value::Json(Arc::new(v))
}
