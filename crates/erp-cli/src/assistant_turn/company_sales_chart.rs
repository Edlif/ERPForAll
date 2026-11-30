// SPDX-License-Identifier: MIT OR Apache-2.0
//! Interactive chart from a completed native report. Provider rendering tools cannot create this artifact.
use erp_fields::{DateTime, Error, Result};
use erp_sdk::ai::LabelledData;
use jiff::civil::Date;
use serde_json::{Value as Json, json};

fn utc_midnight(date: Date, zone: &str) -> std::result::Result<String, jiff::Error> {
    // Match the domain optimizer's local-date semantics, including its calendar endpoints.
    let zone = if matches!(date.year(), 1 | 9999) {
        "UTC"
    } else {
        zone
    };
    let timestamp = date.at(0, 0, 0, 0).in_tz(zone)?.timestamp();
    Ok(DateTime::from_micros(timestamp.as_microsecond()).to_string())
}

pub(super) fn from_result(data: &LabelledData) -> Result<Option<Json>> {
    let receipt = data.value();
    if data.source().model() != Some("sale.order")
        || receipt["name"] != crate::assistant_business::CONSOLIDATED_SALES
        || receipt["status"] != "completed"
    {
        return Ok(None);
    }
    let report = &receipt["result"];
    if report["company_breakdown_omitted"] == true {
        return Err(Error::validation(
            "The company breakdown exceeds the chart limit. Request a shorter period.",
        ));
    }
    let invalid = || Error::invariant("The sales report did not return a valid company breakdown.");
    let dates = |key: &str| {
        report[key]
            .as_str()
            .and_then(|v| v.parse::<Date>().ok())
            .ok_or_else(invalid)
    };
    let from = dates("from_date")?;
    let through = dates("through_date")?;
    let zone = report["timezone"].as_str().ok_or_else(invalid)?;
    let until = through.tomorrow().map_err(|_| invalid())?;
    if through < from || !report["companies"].is_array() {
        return Err(invalid());
    }
    Ok(Some(json!({
        "canvas_type":"company_sales", "title":"Sales per perusahaan",
        "data":{"companies":report["companies"], "from_date":from.to_string(), "through_date":through.to_string(),
            "from_utc":utc_midnight(from,zone).map_err(|_|invalid())?,
            "until_utc":utc_midnight(until,zone).map_err(|_|invalid())?}
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use erp_sdk::ai::{DataSource, ToolName};

    #[test]
    fn only_completed_native_sales_supply_company_data_and_half_open_utc_bounds() {
        let source = DataSource::new(
            ToolName::new("run_action").unwrap(),
            Some("sale.order".into()),
            vec![],
        )
        .unwrap();
        let mut receipt = json!({"name":crate::assistant_business::CONSOLIDATED_SALES,"status":"completed",
            "result":{"companies":[],"timezone":"America/New_York","from_date":"2026-11-01","through_date":"2026-11-30"}});
        let read =
            |receipt: &Json| from_result(&LabelledData::new(source.clone(), receipt.clone()));
        let chart = read(&receipt).unwrap().unwrap();
        assert_eq!(chart["data"]["from_utc"], "2026-11-01 04:00:00");
        assert_eq!(chart["data"]["until_utc"], "2026-12-01 05:00:00");
        receipt["result"]["company_breakdown_omitted"] = json!(true);
        assert!(read(&receipt).is_err());
        receipt["status"] = json!("awaiting_approval");
        assert!(read(&receipt).unwrap().is_none());
        receipt["status"] = json!("completed");
        receipt["name"] = json!("sale.order.other");
        assert!(read(&receipt).unwrap().is_none());
    }
}
