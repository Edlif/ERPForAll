// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;
erp_sdk::addon!(
    name = "calendar_leave",
    depends = ["base", "calendar", "hr_leave"]
);
erp_sdk::model_ref!(Event = "calendar.event");
#[extend(Event, addon = "calendar_leave")]
pub struct LeaveLayer {}
#[methods(Event, addon = "calendar_leave")]
impl LeaveLayer {
    #[method(override)]
    async fn _absence_layer(
        this: &RecordSet<Event>,
        tx: &mut Transaction,
        start: String,
        end: String,
        _sup: Super,
    ) -> Result<Value> {
        let blocks: Value = this
            .env()
            .records("hr.leave.request")?
            .call(tx, "calendar_blocks", (start, end))
            .await?;
        let Value::Json(mut blocks) = blocks else {
            return Err(Error::invariant("Expected an absence calendar."));
        };
        let blocks_mut = Arc::make_mut(&mut blocks)
            .as_array_mut()
            .ok_or_else(|| Error::invariant("Expected absence intervals."))?;
        let users = blocks_mut
            .iter()
            .filter_map(|b| b["user_id"].as_i64())
            .collect::<Vec<_>>();
        if !users.is_empty() {
            let company = this.env().clone();
            let c = tx
                .companies(&company)
                .await?
                .first()
                .ok_or_else(|| Error::access("Choose a calendar company."))?
                .get();
            let people=tx.query("SELECT u.id, u.name FROM res_users u JOIN res_company_users_rel c ON c.user_id=u.id AND c.cid=$1
                                 WHERE u.id=ANY($2::bigint[]) AND u.active AND NOT u.share",&[&c,&users]).await?;
            let names = people
                .iter()
                .map(|r| (r.get::<_, i64>(0), r.get::<_, Option<String>>(1)))
                .collect::<std::collections::BTreeMap<_, _>>();
            for b in blocks_mut {
                if let Some(name) = b["user_id"]
                    .as_i64()
                    .and_then(|id| names.get(&id))
                    .and_then(Option::as_ref)
                {
                    b["user_name"] = erp_sdk::serde_json::json!(name);
                }
            }
        }
        Ok(Value::Json(blocks))
    }
}
