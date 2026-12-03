// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bind a staged original receipt to its immutable record without buffering the file in JSON.
use super::{Receipt, restore::privileged};
use erp_sdk::{Operation, attachments, prelude::*};

#[methods(Receipt, addon = "hr_expense")]
impl Receipt {
    #[method]
    #[rpc(effect=write)]
    async fn restore_upload(
        this: &RecordSet<Receipt>,
        tx: &mut Transaction,
        upload_id: String,
    ) -> Result<i64> {
        if !tx
            .has_group(this.env(), "hr_expense.group_history_importer")
            .await?
        {
            return Err(Error::access(
                "Only an expense history importer may bind an original receipt.",
            ));
        }
        let row = this.as_records();
        let id = row.ensure_one()?.int()?;
        row.check_access(tx, Operation::Write).await?;
        row.lock_for_update(tx, true).await?;
        // Keep a one-way replay key scoped to the uploading principal. The upload
        // credential itself is single-use and never becomes part of the evidence.
        let identity: String = tx
            .query(
                "SELECT encode(sha256(convert_to($1::text||':'||$2::text,'UTF8')),'hex')",
                &[&this.env().uid().to_string(), &upload_id],
            )
            .await?[0]
            .get(0);
        if row.cell(tx, "content_verified").await? == Cell::Bool(true) {
            let existing = row.related(tx, "attachment_id").await?;
            if !existing.is_empty()
                && row.cell(tx, "upload_identity").await? == Cell::Str(identity.into())
            {
                return existing.int();
            }
            return Err(Error::validation(
                "The original file has already been verified. Open the saved receipt.",
            ));
        }
        let Cell::Str(name) = row.cell(tx, "name").await? else {
            return Err(Error::invariant("An original receipt needs a filename."));
        };
        let size = row.cell(tx, "size").await?;
        let digest = row.cell(tx, "sha256").await?;
        let company = row
            .related(tx, "report_id")
            .await?
            .related(tx, "company_id")
            .await?
            .int()?;
        let system = privileged(this.env(), company)?;
        tx.savepoint(async move |tx| {
            let file =
                attachments::bind_upload(tx, "hr.expense.history.receipt", id, &name, &upload_id)
                    .await?;
            if !matches!(size,Cell::Int(n) if i64::from(n)==file.size)
                || digest != Cell::Str(file.sha256.into())
            {
                return Err(Error::validation(
                    "The staged file differs from the original receipt size or SHA-256.",
                ));
            }
            row.with_env(system)
                .write(
                    tx,
                    RawVals::new()
                        .set_cell("attachment_id", Cell::Id(file.id))
                        .set_cell("upload_identity", Cell::Str(identity.into()))
                        .set_cell("content_verified", Cell::Bool(true)),
                )
                .await?;
            Ok(file.id)
        })
        .await
    }

    #[method]
    #[rpc(effect=read)]
    async fn action_download(this: &RecordSet<Receipt>, tx: &mut Transaction) -> Result<Value> {
        let row = this.as_records();
        row.ensure_one()?;
        row.check_access(tx, Operation::Read).await?;
        let attachment = row.related(tx, "attachment_id").await?;
        if attachment.is_empty() {
            return Err(Error::user("Open the file field for an inline receipt."));
        }
        let id = attachment.int()?;
        Ok(Value::Map(Arc::new(
            [
                ("type".to_owned(), Value::str("ir.actions.act_url")),
                (
                    "url".to_owned(),
                    Value::str(format!("/erp/content/{id}?download=true")),
                ),
                ("target".to_owned(), Value::str("download")),
            ]
            .into_iter()
            .collect(),
        )))
    }
}

erp_sdk::model_ref!(Attachment = "ir.attachment");
#[extend(Attachment, addon = "hr_expense")]
pub struct OriginalFile {}

async fn protect(tx: &mut Transaction, records: &Records) -> Result<()> {
    let sealed = tx.query(
        "SELECT 1 FROM hr_expense_history_receipt WHERE attachment_id=ANY($1::bigint[]) LIMIT 1",
        &[&records.ids()],
    ).await?;
    if !sealed.is_empty() {
        return Err(Error::access(
            "This attachment is unavailable for modification.",
        ));
    }
    Ok(())
}

#[methods(Attachment, addon = "hr_expense")]
impl OriginalFile {
    #[method(override)]
    async fn erp_share_content(
        this: &RecordSet<Attachment>,
        tx: &mut Transaction,
        public_read: bool,
        lifetime_seconds: i64,
        sup: Super,
    ) -> Result<String> {
        protect(tx, this.as_records()).await?;
        sup.call(tx, this.as_records(), (public_read, lifetime_seconds))
            .await
    }
    #[method(override)]
    async fn write(
        this: &RecordSet<Attachment>,
        tx: &mut Transaction,
        vals: RawVals,
        sup: Super,
    ) -> Result<()> {
        protect(tx, this.as_records()).await?;
        sup.call(tx, this.as_records(), (vals,)).await
    }
    #[method(override)]
    async fn unlink(this: &RecordSet<Attachment>, tx: &mut Transaction, sup: Super) -> Result<()> {
        protect(tx, this.as_records()).await?;
        sup.call(tx, this.as_records(), ()).await
    }
}
