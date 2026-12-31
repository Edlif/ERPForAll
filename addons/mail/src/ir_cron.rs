// SPDX-License-Identifier: MIT OR Apache-2.0
//! Administrators are told in the application about a scheduled action that keeps failing.
//! The extension lives here; `base` is not edited.

use erp_addon_base::group_graph::{GROUP_SYSTEM, Graph, group_by_xmlid};
use erp_addon_base::ir_cron::IrCron;
use erp_sdk::prelude::*;

/// `ir.cron` whose warnings become personal notifications.
#[extend(IrCron, addon = "mail")]
pub struct CronNotices {}

#[methods(IrCron, addon = "mail")]
impl CronNotices {
    /// Notify every active administrator, who opens the action from the notification. The message
    /// has no author: the action runs as one of them, and an author is not notified. The caller
    /// passes the action in superuser mode; an ordinary user cannot call this.
    #[method(override, sealed)]
    async fn _notify_admin(
        this: &RecordSet<IrCron>,
        tx: &mut Transaction,
        message: String,
        sup: Super,
    ) -> Result<()> {
        sup.call(tx, this.as_records(), (message.clone(),)).await?;
        let Some(group) = group_by_xmlid(tx, GROUP_SYSTEM).await? else {
            return Ok(());
        };
        let groups: Vec<i64> = Graph::load(tx).await?.down([group]).into_iter().collect();
        let text = |error| Error::db(format!("administrators of a scheduled action: {error}"));
        let mut contacts = Vec::new();
        for row in tx
            .query(
                "SELECT DISTINCT p.id::int8 FROM res_groups_users_rel r \
                 JOIN res_users u ON u.id = r.uid AND u.active \
                 JOIN res_partner p ON p.id = u.partner_id AND p.active \
                 WHERE r.gid = ANY($1) ORDER BY 1",
                &[&groups],
            )
            .await?
        {
            contacts.push(row.try_get::<_, i64>(0).map_err(text)?);
        }
        if contacts.is_empty() {
            return Ok(());
        }
        crate::notification::notify(tx, this.as_records(), &contacts, None, &message).await
    }
}
