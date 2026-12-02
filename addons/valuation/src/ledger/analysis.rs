// SPDX-License-Identifier: MIT OR Apache-2.0
//! A signed movement value is additive inside its posting book. Parallel books can
//! value the same physical movement, even when their currencies match.
use super::models::Distribution;
use erp_sdk::{Operation, ValueMap, prelude::*, serde_json::json, web::FormattedReadGroupingSets};

type Scope = (&'static str, &'static str);

fn required_scope(aggregates: &[String]) -> Result<Vec<Scope>> {
    let sums = |field: &str| {
        aggregates
            .iter()
            .any(|a| a.strip_suffix(":sum") == Some(field))
    };
    if sums("exchange_rate") || sums("transaction_rounding") {
        return Err(Error::validation(
            "Rates and rounding increments cannot be summed. Choose inventory value, quantity, or count.",
        ));
    }
    let mut scope = Vec::new();
    if sums("value") || sums("source_value") || sums("transaction_amount") || sums("quantity") {
        scope.push((
            "book_id:count_distinct",
            "Filter Cost Distributions to one posting book before totaling movements.",
        ));
    }
    if sums("value") || sums("source_value") {
        scope.push((
            "currency_id:count_distinct",
            "Filter Cost Distributions to one book currency before totaling inventory values.",
        ));
    }
    if sums("transaction_amount") {
        scope.push((
            "transaction_currency_id:count_distinct",
            "Filter to one transaction currency before totaling document amounts.",
        ));
    }
    if sums("quantity") {
        scope.push((
            "product_id:count_distinct",
            "Filter to one product before totaling quantities in its stock unit.",
        ));
    }
    Ok(scope)
}

fn check_scope(total: &ValueMap, scope: &[Scope]) -> Result<()> {
    for &(key, message) in scope {
        match total.get(key) {
            Some(Value::Int(0 | 1)) => (),
            Some(Value::Int(n)) if *n > 1 => return Err(Error::validation(message)),
            _ => return Err(Error::invariant("Missing valuation analysis scope.")),
        }
    }
    Ok(())
}

#[methods(Distribution, addon = "valuation")]
impl Distribution {
    // Stock moves have a form inside a transfer, but no standalone menu action.
    #[method]
    #[rpc(effect=read)]
    async fn action_open_stock_move(
        this: &RecordSet<Distribution>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        let source = this.ensure_one()?;
        let movement = source.as_records().related(tx, "move_id").await?;
        if movement.is_empty() {
            return Err(Error::validation(
                "This distribution has no source stock move.",
            ));
        }
        movement.check_access(tx, Operation::Read).await?;
        let id = movement.int()?;
        Ok(Value::Json(Arc::new(json!({
            "type": "ir.actions.act_window", "name": format!("Stock move #{id}"),
            "res_model": "stock.move", "res_id": id, "target": "current",
            "views": [[false, "form"]]
        }))))
    }

    #[method(override)]
    async fn formatted_read_grouping_sets(
        this: &RecordSet<Distribution>,
        tx: &mut Transaction,
        mut args: FormattedReadGroupingSets,
        sup: Super,
    ) -> Result<Vec<Vec<Value>>> {
        let scope = required_scope(&args.aggregates)?;
        let records = this.as_records();
        if scope.is_empty() || args.grouping_sets.is_empty() {
            return sup.call(tx, records, (args,)).await;
        }
        // Check the complete filtered population in the same grouped read as the
        // figures. A chart can have one currency per bar and still mix currencies.
        let requested_sets = args.grouping_sets.len();
        let total_index = args
            .grouping_sets
            .iter()
            .position(Vec::is_empty)
            .unwrap_or_else(|| {
                args.grouping_sets.push(Vec::new());
                requested_sets
            });
        let mut internal = Vec::new();
        for &(key, _) in &scope {
            if !args.aggregates.iter().any(|a| a == key) {
                args.aggregates.push(key.to_owned());
                internal.push(key);
            }
        }
        let mut sets: Vec<Vec<Value>> = sup.call(tx, records, (args,)).await?;
        let Some([Value::Map(total)]) = sets.get(total_index).map(Vec::as_slice) else {
            return Err(Error::invariant("Missing valuation analysis total."));
        };
        check_scope(total, &scope)?;
        sets.truncate(requested_sets);
        for row in sets.iter_mut().flatten() {
            let Value::Map(values) = row else {
                return Err(Error::invariant("Invalid valuation analysis row."));
            };
            let values = Arc::make_mut(values);
            for &key in &internal {
                values.shift_remove(key);
            }
        }
        Ok(sets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monetary_totals_require_one_book_and_currency_even_if_grouped() {
        let scope = required_scope(&["value:sum".into()]).unwrap();
        let mut totals = ValueMap::from([
            ("book_id:count_distinct".into(), Value::Int(1)),
            ("currency_id:count_distinct".into(), Value::Int(1)),
        ]);
        assert!(check_scope(&totals, &scope).is_ok());
        for key in ["book_id:count_distinct", "currency_id:count_distinct"] {
            totals.insert(key.into(), Value::Int(2));
            assert!(check_scope(&totals, &scope).is_err());
            totals.insert(key.into(), Value::Int(1));
        }
    }

    #[test]
    fn quantities_and_source_amounts_use_their_own_scope() {
        assert!(required_scope(&["__count".into()]).unwrap().is_empty());
        for (measure, key) in [
            ("quantity:sum", "product_id:count_distinct"),
            (
                "transaction_amount:sum",
                "transaction_currency_id:count_distinct",
            ),
        ] {
            let scope = required_scope(&[measure.into()]).unwrap();
            let totals = ValueMap::from([
                ("book_id:count_distinct".into(), Value::Int(1)),
                (key.into(), Value::Int(2)),
            ]);
            assert!(check_scope(&totals, &scope).is_err());
        }
        for measure in ["exchange_rate:sum", "transaction_rounding:sum"] {
            assert!(required_scope(&[measure.into()]).is_err());
        }
    }
}
