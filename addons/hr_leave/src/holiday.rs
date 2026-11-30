// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{models::Import, request::text, schedule::parse_date};
use erp_sdk::{Operation, prelude::*};
use std::collections::BTreeSet;

const ID26: &str = include_str!("holidays/indonesia-2026.csv");
const ID27: &str = include_str!("holidays/indonesia-2027.csv");
const SOURCE26: &str = "https://jdih.kemnaker.go.id/asset/data_puu/2025kb002.pdf";
const SOURCE27: &str = "https://jdih.kemnaker.go.id/peraturan/detail/3089/keputusan-menteri-ketenagakerjaan-nomor-3-tahun-2026";

struct Item {
    day: Date,
    kind: String,
    name: String,
}
/// The first two columns are fixed ISO date and enum values. The final one supports standard
/// CSV quoting and doubled quotes. Multiline names are explicitly rejected.
fn parse(data: &str) -> Result<Vec<Item>> {
    if data.len() > 256_000 {
        return Err(Error::validation("Import up to 256 KB at a time."));
    }
    let mut lines = data.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim) != Some("date,kind,name") {
        return Err(Error::validation(
            "The first CSV row must be date,kind,name.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let invalid = || Error::validation(format!("Invalid holiday on CSV row {}.", index + 2));
        let mut fields = line.splitn(3, ',').map(str::trim);
        let day = parse_date(fields.next().ok_or_else(invalid)?)?;
        let kind = fields.next().ok_or_else(invalid)?;
        let raw = fields.next().ok_or_else(invalid)?;
        let name = if let Some(inner) = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            let unquoted = inner.replace("\"\"", "");
            if unquoted.contains('"') {
                return Err(invalid());
            }
            inner.replace("\"\"", "\"")
        } else if raw.contains([',', '"']) {
            return Err(invalid());
        } else {
            raw.to_owned()
        };
        if !matches!(kind, "national" | "collective" | "local")
            || name.trim().is_empty()
            || name.len() > 255
            || name.chars().any(char::is_control)
            || !seen.insert(day)
            || items.len() >= 1000
        {
            return Err(invalid());
        }
        items.push(Item {
            day,
            kind: kind.into(),
            name,
        });
    }
    if items.is_empty() {
        return Err(Error::validation("Add at least one holiday row."));
    }
    Ok(items)
}

async fn run(tx: &mut Transaction, rec: &Records, apply: bool) -> Result<Value> {
    rec.ensure_one()?.check_access(tx, Operation::Write).await?;
    if !tx.has_group(rec.env(), "hr.group_hr_manager").await? {
        return Err(Error::access(
            "Only an HR administrator can import holidays.",
        ));
    }
    rec.lock_for_update(tx, true).await?;
    let target = rec.related(tx, "company_id").await?;
    let cid = target.int()?;
    let policy = text(tx, rec, "policy").await?;
    if !matches!(policy.as_str(), "paid" | "deduct") {
        return Err(Error::validation(
            "Choose how collective leave affects the employee's balance.",
        ));
    }
    let kind = rec.related(tx, "type_id").await?;
    if policy == "deduct"
        && (kind.is_empty()
            || kind.cell(tx, "company_id").await? != Cell::Id(cid)
            || kind.cell(tx, "needs_balance").await? != Cell::Bool(true))
    {
        return Err(Error::validation(
            "Choose an allocated leave type in the import company.",
        ));
    }
    let loc = rec.related(tx, "location_id").await?;
    if !loc.is_empty()
        && let Cell::Id(other) = loc.cell(tx, "company_id").await?
        && other != cid
    {
        return Err(Error::validation(
            "Choose a location in the import company.",
        ));
    }
    let source = text(tx, rec, "source").await?;
    let (items, origin) = match source.as_str() {
        "id26" => (parse(ID26)?, SOURCE26),
        "id27" => (parse(ID27)?, SOURCE27),
        "csv" => (parse(&text(tx, rec, "csv_data").await?)?, "CSV"),
        _ => return Err(Error::validation("Choose a holiday source.")),
    };
    let holidays = rec
        .env()
        .without_default_overrides()
        .records("hr.leave.holiday")?;
    let mut new = Vec::new();
    let location = if loc.is_empty() {
        "All locations".to_owned()
    } else {
        format!("{} (#{}).", text(tx, &loc, "name").await?, loc.int()?)
    };
    let deduction = if policy == "deduct" {
        format!(
            "Deduct from {} (#{}).",
            text(tx, &kind, "name").await?,
            kind.int()?
        )
    } else {
        "Close without deduction.".to_owned()
    };
    let mut summary = vec![
        format!("{} (#{cid}) · {location}", text(tx, &target, "name").await?),
        format!("Collective leave: {deduction}"),
        format!("Source: {origin}"),
    ];
    for item in items {
        let domain =
            Domain::field("company_id")?.eq(cid) & Domain::field("day")?.eq(item.day.to_string());
        let domain = if let Some(loc) = loc.ids().first() {
            domain & Domain::field("location_id")?.eq(*loc)
        } else {
            domain & Domain::field("location_id")?.eq(false)
        };
        let existing = holidays.search(tx, &domain).await?;
        let debit = if item.kind == "collective" && policy == "deduct" {
            Cell::Id(kind.int()?)
        } else {
            Cell::Null
        };
        let status = if existing.is_empty() {
            let row = RawVals::new()
                .set_cell("name", Cell::Str(item.name.clone().into()))
                .set_cell("kind", Cell::Str(item.kind.clone().into()))
                .set_cell("company_id", Cell::Id(cid))
                .set_cell(
                    "location_id",
                    loc.ids().first().map_or(Cell::Null, |x| Cell::Id(*x)),
                )
                .set_cell("day", Cell::Date(item.day))
                .set_cell("type_id", debit.clone())
                .set_cell("source", Cell::Str(origin.into()));
            new.push(row);
            "Add"
        } else {
            if text(tx, &existing, "name").await? != item.name
                || text(tx, &existing, "kind").await? != item.kind
                || existing.cell(tx, "type_id").await? != debit
            {
                return Err(Error::validation(format!(
                    "{} already has a different holiday or deduction policy. Review that record before importing.",
                    item.day
                )));
            }
            "Already present"
        };
        summary.push(format!(
            "{status} · {} · {} · {}{}",
            item.day,
            item.name,
            item.kind,
            if debit != Cell::Null {
                " · deduct from leave balance"
            } else {
                ""
            }
        ));
    }
    let summary = summary.join("\n");
    if apply {
        if !new.is_empty() && text(tx, rec, "preview").await? != summary {
            return Err(Error::validation(
                "Preview the current rows and deduction policy before applying.",
            ));
        }
        if !new.is_empty() {
            holidays.create(tx, new).await?;
        }
    } else {
        rec.write(
            tx,
            RawVals::new().set_cell("preview", Cell::Str(summary.into())),
        )
        .await?;
    }
    Ok(Value::Bool(true))
}
#[methods(Import, addon = "hr_leave")]
impl Import {
    #[method]
    #[rpc(effect=write)]
    async fn action_preview(this: &RecordSet<Import>, tx: &mut Transaction) -> Result<Value> {
        run(tx, this.as_records(), false).await
    }
    #[method]
    #[rpc(effect=write)]
    async fn action_import(this: &RecordSet<Import>, tx: &mut Transaction) -> Result<Value> {
        tx.savepoint(async |tx| run(tx, this.as_records(), true).await)
            .await
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use super::*;
    #[test]
    fn both_government_calendars_include_all_observed_dates() {
        for (data, n) in [(ID26, 17), (ID27, 18)] {
            let rows = parse(data).unwrap();
            assert_eq!(rows.iter().filter(|r| r.kind == "national").count(), n);
            assert_eq!(rows.iter().filter(|r| r.kind == "collective").count(), 8);
        }
    }
    #[test]
    fn csv_handles_quoted_commas_and_rejects_duplicate_dates() {
        let row = "date,kind,name\n2026-02-01,local,\"Closure, east\"";
        assert_eq!(parse(row).unwrap()[0].name, "Closure, east");
        assert!(parse(&format!("{row}\n2026-02-01,national,Duplicate")).is_err());
        assert!(parse("date,kind,name\n2026-02-01x,local,Invalid").is_err());
    }
}
