// SPDX-License-Identifier: MIT OR Apache-2.0
//! Durable recipient receipts. The outbox consumer writes these with its acknowledgement.

use erp_sdk::prelude::*;

#[model(name = "mail.notification", description = "Message Delivery", addon = "mail",
    company_access = parent(edge = "partner_id"),
    keys = [key(name = "_recipient_transport", fields = ["message_id", "partner_id", "transport"], message = "This message already has a delivery for this recipient and transport.")],
    indexes = [
        ("_pending", "(state, transport, id)"),
        ("_in_app_unread_message", "(partner_id, message_id DESC) WHERE transport IN ('inbox','push') AND state='delivered' AND inbox_read IS NOT TRUE"),
        ("_in_app_read_message", "(partner_id, message_id DESC) WHERE transport IN ('inbox','push') AND state='delivered' AND inbox_read IS TRUE")
    ])]
pub struct MailNotification {
    #[field(
        many2one,
        comodel = "mail.message",
        required = true,
        ondelete = "cascade",
        index = true
    )]
    pub message_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner",
        required = true,
        ondelete = "cascade",
        index = true
    )]
    pub partner_id: Option<RecId>,
    #[field(selection, selection = [("email", "E-mail"), ("inbox", "Inbox"), ("push", "Push")], required = true)]
    pub transport: Option<Arc<str>>,
    #[field(selection, selection = [("pending", "Pending"), ("delivered", "Delivered"), ("failed", "Failed"), ("revoked", "Revoked")], required = true)]
    pub state: Option<Arc<str>>,
    /// The recipient acknowledged this message in Discuss.
    #[field(boolean, default = false)]
    pub inbox_read: bool,
}

/// The fan-out request is eventful. History-only messages and ordinary chatter reads incur no
/// outbox work. The native host installs this hook next to the chatter history hook.
#[model(name = "mail.delivery.request", description = "Message Fan-out Request", addon = "mail", eventful = true,
    keys = [key(name = "_message", fields = ["message_id"], message = "A message has one fan-out request.")])]
pub struct MailDeliveryRequest {
    #[field(
        many2one,
        comodel = "mail.message",
        required = true,
        ondelete = "cascade"
    )]
    pub message_id: Option<RecId>,
}

/// The most messages that one transaction may announce.
pub(crate) const MAX_FAN_OUT: usize = 4096;

#[derive(Default)]
struct Posted(std::collections::BTreeSet<i64>);

pub(crate) fn posted(tx: &mut Transaction, id: i64) -> Result<()> {
    let pending = &mut tx.extension::<Posted>().0;
    if pending.len() >= MAX_FAN_OUT && !pending.contains(&id) {
        return Err(Error::new(
            erp_sdk::ErrorKind::ResourceExhausted,
            format!("A transaction may fan out up to {MAX_FAN_OUT} messages."),
        ));
    }
    pending.insert(id);
    Ok(())
}

/// Whether this transaction may announce another message.
pub(crate) fn has_room(tx: &mut Transaction) -> bool {
    tx.extension::<Posted>().0.len() < MAX_FAN_OUT
}

/// Tell `partners` about `record` in a notification of their own, which is not part of its chatter.
/// The caller has checked access to the record and chosen who is told.
pub(crate) async fn notify(
    tx: &mut Transaction,
    record: &Records,
    partners: &[i64],
    author: Option<i64>,
    subject: &str,
) -> Result<()> {
    let rows = tx
        .query(
            "SELECT gen_random_uuid()::text, current_database()::text",
            &[],
        )
        .await?;
    let row = rows
        .first()
        .ok_or_else(|| Error::invariant("a message key query returned no row"))?;
    let text = |error| Error::db(format!("the key of a notification: {error}"));
    let uuid: String = row.try_get(0).map_err(text)?;
    let database: String = row.try_get(1).map_err(text)?;
    let (model, id) = (record.model_name(), record.int()?);
    let key = crate::post::message_id(&uuid, id, model, &database);
    let mut body = String::new();
    crate::post::escape_into(&mut body, subject);
    let vals = RawVals::new()
        .set_cell("model", Cell::Str(model.into()))
        .set_cell("res_id", Cell::Id(id))
        .set_cell("message_type", Cell::Str("user_notification".into()))
        .set_cell("message_id", Cell::Str(key.into()))
        .set_cell("author_id", author.map_or(Cell::Null, Cell::Id))
        .set_cell("subject", Cell::Str(subject.into()))
        .set_cell("body", Cell::Str(body.into()))
        .set_commands(
            "notified_partner_ids",
            [Command::set(crate::post::rec_ids(partners, "partner")?)],
        );
    let message = crate::post::create_message(tx, record.env(), vals).await?;
    posted(tx, message)
}

/// Register on every runtime that delivers notifications from chatter or scheduled posts.
pub const DELIVERY_HOOK: erp_sdk::PrecommitHook =
    erp_sdk::PrecommitHook::new("mail.delivery", persist_requests);

fn persist_requests(tx: &mut Transaction) -> erp_sdk::BoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let ids: Vec<_> = std::mem::take(&mut tx.extension::<Posted>().0)
            .into_iter()
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        // A saved-point post may have rolled back or a caller may have deleted its message.
        let rows = tx
            .query(
                "SELECT id::bigint FROM mail_message WHERE id=ANY($1::bigint[]) ORDER BY id",
                &[&ids],
            )
            .await?;
        let mut values = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row
                .try_get(0)
                .map_err(|_| Error::invariant("Invalid fan-out message."))?;
            values.push(RawVals::new().set_cell("message_id", Cell::Id(id)));
        }
        if !values.is_empty() {
            tx.env()
                .with_context_replaced(erp_sdk::Context::new())
                .sudo(true)
                .records("mail.delivery.request")?
                .create(tx, values)
                .await?;
        }
        Ok(())
    })
}
