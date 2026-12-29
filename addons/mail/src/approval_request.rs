// SPDX-License-Identifier: MIT OR Apache-2.0
//! The people whom an approval request concerns are told in the application.
//! The extension lives here; `base` is not edited.

use erp_sdk::prelude::*;

erp_sdk::model_ref!(Request = "approval.request.view");

/// `approval.request.view` whose events become personal notifications.
#[extend(Request, addon = "mail")]
pub struct RequestNotices {}

#[methods(Request, addon = "mail")]
impl RequestNotices {
    /// Notify the active users, except the one who acts. The requests above the number that one
    /// transaction may announce stay without a notification. The caller has chosen users who can
    /// open the request; an ordinary user cannot call this.
    #[method(override, sealed)]
    async fn _notify_users(
        this: &RecordSet<Request>,
        tx: &mut Transaction,
        user_ids: Vec<i64>,
        subject: String,
        sup: Super,
    ) -> Result<()> {
        let args = (user_ids.clone(), subject.clone());
        let (): () = sup.call(tx, this.as_records(), args).await?;
        if !crate::notification::has_room(tx) {
            return Ok(());
        }
        let rows = tx
            .query(
                "SELECT ARRAY(SELECT DISTINCT p.id::int8 FROM res_users u \
                     JOIN res_partner p ON p.id = u.partner_id AND p.active \
                     WHERE u.id = ANY($1) AND u.active AND u.id <> $2 ORDER BY 1), \
                 (SELECT a.partner_id::int8 FROM res_users a WHERE a.id = $2)",
                &[&user_ids, &this.env().uid()],
            )
            .await?;
        let row = rows
            .first()
            .ok_or_else(|| Error::invariant("a contact query returned no row"))?;
        let contact = |error| Error::db(format!("the contacts of an approval request: {error}"));
        let contacts: Vec<i64> = row.try_get(0).map_err(contact)?;
        let author: Option<i64> = row.try_get(1).map_err(contact)?;
        if contacts.is_empty() {
            return Ok(());
        }
        crate::notification::notify(tx, this.as_records(), &contacts, author, &subject).await
    }
}
