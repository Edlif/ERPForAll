// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_addon_reporting::line::CellKind;

#[derive(Default)]
pub(super) struct OpenReceipts {
    pub(super) received_values: BTreeMap<i64, Decimal>,
    pub(super) billed_values: BTreeMap<i64, Decimal>,
    quantity: BTreeMap<i64, Decimal>,
    dates: BTreeMap<(i64, Date), Decimal>,
    corrections: BTreeMap<i64, Decimal>,
}
pub(super) fn corrections(company: i64, date: Date) -> Source {
    Source::new(
        "stock.cost.bill.variance",
        "purchase_line_id",
        "amount",
        json!([
            ["company_id", "=", company],
            ["adjustment_id.state", "=", "posted"],
            ["adjustment_id.date", "<=", date.to_string()]
        ]),
    )
}
impl OpenReceipts {
    pub(super) async fn read(cx: &mut ReportCx<'_>, company: i64, date: Date) -> Result<Self> {
        let [receipts, bills] = Comparison::Clearing.sources(company, date);
        let mut report = Self::default();
        let limit = cx.bounds().export_max_rows;
        // Purchase is an optional addon. The source id is a full-width bigint, which
        // cannot be used as an ORM group-by key. Page under the caller's record rules.
        for (source, fields) in [
            (
                receipts,
                &[
                    "purchase_line_id",
                    "source_value",
                    "quantity",
                    "event",
                    "recognition_date",
                ][..],
            ),
            (bills, &["purchase_line_id", "value", "quantity"][..]),
            (
                corrections(company, date),
                &["purchase_line_id", "amount"][..],
            ),
        ] {
            let records = cx.env().records(source.model)?;
            let domain = Domain::from_json(&source.domain)?;
            let paging = SearchOptions::new().order("id asc").limit(512);
            let mut after = None;
            loop {
                let page = records
                    .search_after(cx.tx(), &domain, &paging, after.as_ref())
                    .await?;
                for row in page
                    .records
                    .read_with(cx.tx(), fields, erp_sdk::Load::Raw)
                    .await?
                {
                    report.include(&row, source.amount)?;
                    if report.dates.len() > limit || report.quantity.len() > limit {
                        return Err(Error::validation(
                            "Too many purchase lines or dated receipt groups. Review the reconciliation reporting limit.",
                        ));
                    }
                }
                after = page.next;
                if after.is_none() {
                    break;
                }
            }
        }
        Ok(report)
    }

    fn include(&mut self, row: &BTreeMap<String, Value>, field: &str) -> Result<()> {
        let po = match row.get("purchase_line_id") {
            Some(Value::BigInt(id)) => id.get(),
            _ => {
                return Err(Error::invariant(
                    "Missing purchase-line identity on inventory evidence.",
                ));
            }
        };
        let decimal = |key: &str| match row.get(key) {
            Some(Value::Decimal(v)) => Ok(*v),
            _ => Err(Error::invariant(
                "Missing exact amount on purchase reconciliation evidence.",
            )),
        };
        let amount = decimal(field)?;
        let q = self.quantity.entry(po).or_default();
        match field {
            "source_value" => {
                add(self.received_values.entry(po).or_default(), amount)?;
                let qty = decimal("quantity")?;
                add(q, qty)?;
                if matches!(row.get("event"),Some(Value::Str(s)) if s.as_ref()=="receipt") {
                    let day = match row.get("recognition_date") {
                        Some(Value::Date(day)) => Some(*day),
                        Some(Value::Str(day)) => Date::parse_odoo(day),
                        _ => None,
                    }
                    .ok_or_else(|| Error::invariant("Missing receipt accounting date."))?;
                    add(self.dates.entry((po, day)).or_default(), qty)?;
                }
            }
            "value" => {
                add(self.billed_values.entry(po).or_default(), amount)?;
                *q = q.checked_sub(decimal("quantity")?).ok_or_else(overflow)?;
            }
            "amount" => add(self.corrections.entry(po).or_default(), amount)?,
            _ => return Err(Error::invariant("Unknown purchase reconciliation amount.")),
        }
        Ok(())
    }
    pub(super) fn cells(
        &self,
        key: i64,
        end: Date,
        scale: u32,
        currency: i64,
    ) -> Result<Vec<ReportCell>> {
        let q = self.quantity.get(&key).copied().unwrap_or_default();
        let range = (key, Date::from_days(i32::MIN))..=(key, Date::from_days(i32::MAX));
        let days = age(
            self.dates
                .range(range)
                .rev()
                .map(|((_, day), qty)| (*day, *qty)),
            q,
            end,
        )?;
        Ok(vec![
            ReportCell::monetary(Some(self.corrected(key)), scale, Some(currency)),
            ReportCell::number(CellKind::Decimal, Some(q), 4),
            ReportCell::number(CellKind::Integer, days.map(Decimal::from), 0),
        ])
    }
    pub(super) fn corrected(&self, key: i64) -> Decimal {
        self.corrections.get(&key).copied().unwrap_or_default()
    }
    pub(super) fn open_qty(&self, key: i64) -> Decimal {
        self.quantity.get(&key).copied().unwrap_or_default()
    }
}
fn add(value: &mut Decimal, other: Decimal) -> Result<()> {
    *value = value.checked_add(other).ok_or_else(overflow)?;
    Ok(())
}
fn overflow() -> Error {
    Error::validation("Receipt ageing exceeds decimal precision.")
}
/// At PO-line level apply supplier bills and returns against the oldest receipt exposure first.
fn age(
    rows: impl Iterator<Item = (Date, Decimal)>,
    mut open: Decimal,
    end: Date,
) -> Result<Option<i64>> {
    if open <= Decimal::ZERO {
        return Ok(None);
    }
    for (day, qty) in rows {
        open = open.checked_sub(qty).ok_or_else(overflow)?;
        if open <= Decimal::ZERO {
            return Ok(Some(i64::from(end.days()) - i64::from(day.days())));
        }
    }
    // An unmatched supplier credit can have open units before the first receipt.
    Ok(None)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_width_purchase_ids_keep_receipts_bills_and_credits_in_the_same_group() {
        let po = i64::MAX - 1;
        let mut report = OpenReceipts::default();
        let mut row = BTreeMap::from([
            (
                "purchase_line_id".to_owned(),
                Value::BigInt(erp_sdk::BigInt::from_i64(po)),
            ),
            ("source_value".to_owned(), Value::Decimal(Decimal::from(60))),
            ("event".to_owned(), Value::str("receipt")),
            (
                "recognition_date".to_owned(),
                Value::Date(Date::from_days(1)),
            ),
            ("quantity".to_owned(), Value::Decimal(6.into())),
        ]);
        report.include(&row, "source_value").unwrap();
        row.insert("value".to_owned(), Value::Decimal(40.into()));
        row.insert("quantity".to_owned(), Value::Decimal(4.into()));
        report.include(&row, "value").unwrap();
        row.insert("event".to_owned(), Value::str("vendor_return"));
        row.insert("source_value".to_owned(), Value::Decimal((-10).into()));
        row.insert("quantity".to_owned(), Value::Decimal((-1).into()));
        report.include(&row, "source_value").unwrap();
        row.insert("amount".to_owned(), Value::Decimal(2.into()));
        report.include(&row, "amount").unwrap();
        assert_eq!(report.received_values[&po], Decimal::from(50));
        assert_eq!(report.billed_values[&po], Decimal::from(40));
        assert_eq!(report.corrected(po), Decimal::from(2));
        assert_eq!(report.open_qty(po), Decimal::ONE);
    }

    #[test]
    fn ageing_counts_from_oldest_unsettled_receipt() {
        let rows = [
            (Date::from_days(5), Decimal::from(3)),
            (Date::from_days(12), Decimal::from(5)),
        ];
        assert_eq!(
            age(rows.iter().rev().copied(), 4.into(), Date::from_days(15)).unwrap(),
            Some(3)
        );
        assert_eq!(
            age(rows.iter().rev().copied(), 6.into(), Date::from_days(15)).unwrap(),
            Some(10)
        );
        assert_eq!(
            age(
                rows.iter().rev().copied(),
                Decimal::ZERO,
                Date::from_days(15)
            )
            .unwrap(),
            None
        );
        assert_eq!(
            age(rows.iter().rev().copied(), 9.into(), Date::from_days(15)).unwrap(),
            None
        );
    }
}
