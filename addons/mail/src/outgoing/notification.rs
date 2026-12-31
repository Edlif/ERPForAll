// SPDX-License-Identifier: MIT OR Apache-2.0
//! Chatter notifications over the company relay. The queue holds no text: a notification is
//! written when it leaves, by a job that runs as its recipient, so the recipient's own rights at
//! that moment decide what may be told.

use super::{KIND, invalid_row};
use erp_sdk::jobs::{EnqueueRequest, Priority, RunAs};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{FieldOp, Operation, PublicOrigin, UserId, ValueMap};

/// The priority of a notification; documents and everything else have 5.
const LATER: u8 = 7;

/// Queue the pending email `receipts` whose recipient is an active internal user of a company that
/// sends notifications over its relay. The others stay as they are. Call it in the transaction
/// that wrote the receipts, as the system principal: each job runs as its recipient.
///
/// # Errors
/// The database's, and `Access` for another principal.
pub async fn queue_notifications(tx: &mut Transaction, receipts: &[i64]) -> Result<()> {
    let rows = tx
        .query(
            "WITH chosen AS (
                 SELECT DISTINCT ON (n.id) n.id,n.message_id,msg.model,msg.res_id,p.email,u.id AS uid,u.company_id
                   FROM mail_notification n JOIN mail_message msg ON msg.id=n.message_id
                   JOIN res_partner p ON p.id=n.partner_id JOIN res_users u ON u.partner_id=p.id
                   JOIN mail_smtp_relay r ON r.company_id=u.company_id AND r.send_notifications
                  WHERE n.id=ANY($1::bigint[]) AND n.transport='email' AND n.state='pending'
                    AND msg.model IS NOT NULL AND msg.res_id IS NOT NULL
                    AND p.active AND u.active AND NOT COALESCE(u.share,false)
                    AND NOT EXISTS (SELECT 1 FROM ir_config_parameter WHERE key='database.neutralized' AND value='true')
                  ORDER BY n.id,u.id
             ), queued AS (
                 INSERT INTO mail_outgoing (message_id,company_id,source_model,source_id,recipient,subject,state,attempts,smtp_message_id,notification_id)
                 SELECT message_id,company_id,model,res_id,email,'Notification','pending',0,uuidv7()::text || '@erpforall.invalid',id FROM chosen
                 ON CONFLICT (message_id,recipient) DO NOTHING RETURNING id,notification_id
             )
             SELECT q.id::bigint,c.uid::bigint FROM queued q JOIN chosen c ON c.id=q.notification_id ORDER BY q.id",
            &[&receipts],
        )
        .await?;
    let env = tx.env();
    // one enqueue takes at most 1,024 jobs
    for rows in rows.chunks(1000) {
        let mut ids: Vec<i64> = Vec::with_capacity(rows.len());
        let mut requests = Vec::with_capacity(rows.len());
        for row in rows {
            let id = row.try_get(0).map_err(|_| invalid_row())?;
            let user = UserId::new(row.try_get(1).map_err(|_| invalid_row())?)?;
            ids.push(id);
            // a post to many followers does not hold up the emails to customers
            requests.push(
                EnqueueRequest::new(KIND)
                    .payload(&json!({"id":id}))?
                    .priority(Priority::new(LATER)?)
                    .run_as(RunAs::User(user)),
            );
        }
        super::start(tx, &env, &ids, requests).await?;
    }
    Ok(())
}

/// Write the notification of `receipt` for the user of the environment: subject and text. The
/// message, its record and its author are read with that user's rights in all own companies.
///
/// # Errors
/// `Access` or `Missing` when the user may not read the message or its record, or no longer
/// receives notifications at `recipient` over the relay of `company`.
pub(super) async fn write(
    tx: &mut Transaction,
    receipt: i64,
    company: i64,
    recipient: &str,
) -> Result<(String, String)> {
    let env = tx
        .env()
        .with_context([("allowed_company_ids", Value::list([]))]);
    let rows = tx
        .query(
            "SELECT n.message_id::bigint,msg.model::text,msg.res_id::bigint
               FROM mail_notification n JOIN mail_message msg ON msg.id=n.message_id
               JOIN res_partner p ON p.id=n.partner_id JOIN res_users u ON u.partner_id=p.id
               JOIN mail_smtp_relay r ON r.company_id=u.company_id AND r.send_notifications
              WHERE n.id=$1::bigint AND u.id=$2::bigint AND u.company_id=$3::bigint AND p.email=$4::text
                AND p.active AND u.active AND NOT COALESCE(u.share,false)",
            &[&receipt, &env.uid(), &company, &recipient],
        )
        .await?;
    let row = rows
        .first()
        .ok_or_else(|| Error::access("The user no longer receives this notification by email."))?;
    let id = |i: usize| row.try_get::<_, i64>(i).map_err(|_| invalid_row());
    let model: String = row.try_get(1).map_err(|_| invalid_row())?;
    let message = env.records("mail.message")?.browse([id(0)?])?;
    message.check_access(tx, Operation::Read).await?;
    let record = env.records(&model)?.browse([id(2)?])?;
    record.check_access(tx, Operation::Read).await?;

    // Like the thread, the email does not name an author whom the reader may not see.
    let mut author = None;
    if let Cell::Id(partner) = message.cell(tx, "author_id").await? {
        let partner = env.records("res.partner")?.browse([partner])?;
        if partner.has_access(tx, Operation::Read).await? {
            author = text(tx, &partner, "name").await?;
        }
    }
    let link = link(tx, &record).await?;
    let (subject, opening, content) = if model == "discuss.channel" {
        let subject = match author {
            Some(author) => format!("{author} sent you a private message"),
            None => "You have a private message".to_owned(),
        };
        (subject.clone(), format!("{subject}."), String::new())
    } else {
        let name = text(tx, &record, "display_name")
            .await?
            .unwrap_or_else(|| record.spec().description.to_string());
        let content = text(tx, &message, "body").await?.unwrap_or_default();
        let (subject, opening) = match author {
            Some(author) => (
                format!("{author}: {name}"),
                format!("{author} wrote on {name}:"),
            ),
            None => (name.clone(), format!("New message on {name}:")),
        };
        (subject, opening, plain_text(&content))
    };
    let subject = subject
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    let closing = format!(
        "Open it in ERPForAll: {link}\n\nAnswer there: a reply to this email does not reach the record."
    );
    let body = [opening, content, closing]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok((subject, body))
}

async fn text(tx: &mut Transaction, record: &Records, field: &str) -> Result<Option<String>> {
    Ok(match record.cell(tx, field).await? {
        Cell::Str(text) if !text.trim().is_empty() => Some(text.to_string()),
        _ => None,
    })
}

/// Where the user opens `record`: the first action of the own menus that shows it, else the start
/// page.
async fn link(tx: &mut Transaction, record: &Records) -> Result<String> {
    let env = record.env();
    let origin = env.generation_attachment::<PublicOrigin>()?;
    let mut link = format!("{}/erp", origin.0.trim_end_matches('/'));
    let (model, id) = (record.model_name(), record.int()?);
    if model == "discuss.channel" {
        let rows = tx
            .query(
                "SELECT res_id::bigint FROM ir_model_data WHERE module='mail'
                    AND name='discuss_workspace_action' AND model='ir.actions.client'",
                &[],
            )
            .await?;
        if let Some(row) = rows.first() {
            let action: i64 = row.try_get(0).map_err(|_| invalid_row())?;
            link.push_str(&format!("/action-{action}"));
        }
        return Ok(link);
    }
    let actions = env.records("ir.actions.act_window")?;
    // the web client, which owns the menus, is not a dependency of this addon
    if !tx.has_method(actions.model_id(), "erp_resolve_record_action") {
        return Ok(link);
    }
    let found: Value = actions
        .call(
            tx,
            "erp_resolve_record_action",
            (model.to_owned(), id, 1_u64, None::<ValueMap>),
        )
        .await?;
    if let Value::Json(found) = found
        && let Some(action) = found["action"]["id"].as_i64()
    {
        link.push_str(&format!("/action-{action}?id={id}&view_type=form"));
        if tx
            .has_field_access(env, model, "company_id", FieldOp::Read)
            .await?
            && let Cell::Id(company) = record.cell(tx, "company_id").await?
        {
            link.push_str(&format!("&cids={company}"));
        }
    }
    Ok(link)
}

/// Settle the receipt of a notification with the outcome of its email, and that of another user
/// of the same mailbox, which gets a message once. A document has no receipt.
pub(super) async fn settle(tx: &mut Transaction, id: i64, state: &str) -> Result<()> {
    tx.execute(
        "UPDATE mail_notification n SET state=$2::text FROM mail_outgoing o, res_partner p
          WHERE o.id=$1::bigint AND o.notification_id IS NOT NULL AND n.message_id=o.message_id
            AND n.transport='email' AND n.state='pending' AND p.id=n.partner_id
            AND (n.id=o.notification_id OR p.email=o.recipient)",
        &[&id, &state],
    )
    .await?;
    Ok(())
}

/// The text of sanitized chatter HTML, with a line break where a block or a `<br>` ends a line.
pub(crate) fn plain_text(html: &str) -> String {
    const INLINE: [&str; 12] = [
        "a", "b", "i", "u", "s", "em", "strong", "span", "code", "small", "sub", "sup",
    ];
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, tagged)) = rest.split_once('<') {
        text.push_str(before);
        let (tag, after) = tagged.split_once('>').unwrap_or((tagged, ""));
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();
        if name == "br" || (!INLINE.contains(&name) && !text.ends_with('\n')) {
            text.push('\n');
        }
        rest = after;
    }
    text.push_str(rest);
    text.trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn plain_text_keeps_the_lines_and_drops_the_markup() {
        assert_eq!(
            plain_text(
                "<p>Hi <a href=\"#\">@Ann</a>, 5 &lt; 6 &amp;lt;<br>next</p><ul><li>one</li></ul>"
            ),
            "Hi @Ann, 5 < 6 &lt;\nnext\none"
        );
        assert_eq!(plain_text(""), "");
    }
}
