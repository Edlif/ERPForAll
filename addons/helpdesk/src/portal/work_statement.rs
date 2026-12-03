// SPDX-License-Identifier: MIT OR Apache-2.0
//! Retain the service quantities a customer actually saw on a historical ticket.
use super::{Ticket, bounded};
use crate::{history::OriginalFields, workflow::managed_write};
use erp_sdk::{
    Operation,
    prelude::*,
    serde_json::{self, Value as Json, json},
};
use std::collections::BTreeSet;

fn text(fields: &mut OriginalFields, key: &str, max: usize) -> Result<String> {
    let v: String = fields.take(key)?;
    bounded(&v, max, key)?;
    Ok(v)
}

fn quantity(value: &str) -> Result<Decimal> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    {
        return Err(Error::validation("Supply a published decimal quantity."));
    }
    Decimal::from_str_exact(value).map_err(|_| {
        Error::validation("The original quantity exceeds the supported decimal precision.")
    })
}

fn exact_add(left: Decimal, right: Decimal) -> Option<Decimal> {
    let left = left.normalize();
    let right = right.normalize();
    let mut scale = left.scale().max(right.scale());
    let scaled = |value: Decimal| {
        value
            .mantissa()
            .checked_mul(10_i128.pow(scale - value.scale()))
    };
    let mut total = scaled(left)?.checked_add(scaled(right)?)?;
    while scale > 0 && total % 10 == 0 {
        total /= 10;
        scale -= 1;
    }
    Decimal::try_from_i128_with_scale(total, scale).ok()
}

fn normalize(original: &str) -> Result<Json> {
    if original.len() > 1024 * 1024 {
        return Err(Error::validation(
            "Send at most 1 MiB per published service statement.",
        ));
    }
    let input: Json = serde_json::from_str(original)
        .map_err(|_| Error::validation("Supply a valid published work statement."))?;
    let mut fields = OriginalFields::open(input)?;
    let source_key = text(&mut fields, "source_key", 255)?;
    let unit = text(&mut fields, "unit", 80)?;
    let total: String = fields.take("total")?;
    let displayed: Option<String> = fields.take("display_total")?;
    if let Some(label) = &displayed {
        bounded(label, 80, "a displayed total")?;
    }
    let rows: Vec<Json> = fields.take("rows")?;
    fields.finish()?;
    if rows.is_empty() || rows.len() > 500 {
        return Err(Error::validation(
            "Restore one to 500 published service rows in a statement.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut keys = Vec::with_capacity(rows.len());
    let mut public = Vec::with_capacity(rows.len());
    let mut sum = Decimal::ZERO;
    for row in rows {
        let mut data = OriginalFields::open(row)?;
        let key = text(&mut data, "source_key", 255)?;
        if !seen.insert(key.clone()) {
            return Err(Error::validation(
                "Published service rows need distinct source identifiers.",
            ));
        }
        let date: String = data.take("date")?;
        if Date::parse_odoo(&date).is_none_or(|d| d.to_string() != date) {
            return Err(Error::validation(
                "Use an original date in YYYY-MM-DD format.",
            ));
        }
        let worker = text(&mut data, "worker", 512)?;
        let description: String = data.take("description")?;
        if description.len() > 8192 || description.contains('\0') {
            return Err(Error::validation(
                "Supply at most 8192 bytes of published service description.",
            ));
        }
        let amount: String = data.take("quantity")?;
        sum = exact_add(sum, quantity(&amount)?).ok_or_else(|| {
            Error::validation("The original work total exceeds decimal precision.")
        })?;
        let display = text(&mut data, "display_quantity", 80)?;
        data.finish()?;
        keys.push(key);
        public.push(json!({"date":date,"worker":worker,"description":description,"quantity":amount,"display_quantity":display}));
    }
    if sum != quantity(&total)? {
        return Err(Error::validation(
            "The original work total differs from the published service lines.",
        ));
    }
    // Persist the portal projection once; the directory never requests the document or its rows.
    Ok(
        json!({"source_key":source_key,"row_keys":keys,"public":{"unit":unit,"rows":public,"total":total,"display_total":displayed}}),
    )
}

#[methods(Ticket, addon = "helpdesk")]
impl Ticket {
    #[method]
    #[rpc(effect=write)]
    async fn restore_public_work_statement(
        this: &RecordSet<Ticket>,
        tx: &mut Transaction,
        original: String,
    ) -> Result<i64> {
        if !tx
            .has_group(this.env(), "helpdesk.group_helpdesk_manager")
            .await?
        {
            return Err(Error::access(
                "Only a Helpdesk manager may restore a published work statement.",
            ));
        }
        let ticket = this.as_records();
        let id = ticket.ensure_one()?.int()?;
        ticket.check_access(tx, Operation::Write).await?;
        let evidence = normalize(&original)?;
        ticket.lock_for_update(tx, true).await?;
        if ticket.cell(tx, "original_source").await?.is_null() {
            return Err(Error::validation(
                "Restore the original ticket before its published service statement.",
            ));
        }
        match ticket.cell(tx, "original_work_statement").await? {
            Cell::Null => {
                managed_write(
                    tx,
                    ticket,
                    RawVals::new()
                        .set_cell("original_work_statement", Cell::Json(Arc::new(evidence))),
                )
                .await?
            }
            Cell::Json(saved) if saved.as_ref() == &evidence => {}
            _ => {
                return Err(Error::validation(
                    "This ticket already has different original work evidence.",
                ));
            }
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_small_fraction_cannot_disappear_into_a_large_service_quantity() {
        assert_eq!(exact_add(Decimal::MAX, Decimal::new(1, 1)), None);
        assert_eq!(
            exact_add(Decimal::new(25, 2), Decimal::new(75, 2)),
            Some(Decimal::ONE)
        );
    }
    #[test]
    fn public_projection_is_ordered_and_keeps_its_source_keys_private() {
        let row = json!({"source_key":"private-1","date":"2026-03-07","worker":"Published support engineer","description":"","quantity":"0.1","display_quantity":"00:06"});
        let mut second = row.clone();
        second["source_key"] = "private-2".into();
        second["quantity"] = "0.2".into();
        second["display_quantity"] = "00:12".into();
        let base = json!({"source_key":"private-report","unit":"hours","total":"0.3","display_total":"00:18","rows":[row.clone(),second]});
        assert!(
            matches!(normalize(&base.to_string()),Ok(ref v) if v["public"]["total"]=="0.3" && !v["public"].to_string().contains("private-") && v["row_keys"]==json!(["private-1","private-2"]))
        );
        let mut invalid = base.clone();
        invalid["rows"][1]["source_key"] = "private-1".into();
        assert!(normalize(&invalid.to_string()).is_err());
        invalid = base.clone();
        invalid["rows"][1]["internal_cost"] = 1.into();
        assert!(normalize(&invalid.to_string()).is_err());
        invalid = base.clone();
        invalid["total"] = "0.300000000000000001".into();
        assert!(normalize(&invalid.to_string()).is_err());
        invalid = base.clone();
        invalid["rows"][0]["date"] = "2026-02-31".into();
        assert!(normalize(&invalid.to_string()).is_err());
        invalid = base;
        invalid["rows"][0]["quantity"] = "1E+50".into();
        assert!(normalize(&invalid.to_string()).is_err());
    }
}
