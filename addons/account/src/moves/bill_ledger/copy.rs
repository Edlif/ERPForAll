// SPDX-License-Identifier: MIT OR Apache-2.0
//! Duplicate the commercial assignment. Posting the new bill builds its own expense items.
use crate::moves::AccountMove;
use erp_sdk::ValueMap;
use erp_sdk::prelude::*;

fn generated_expense(command: &Value) -> bool {
    matches!(command, Value::List(parts)
        if matches!(parts.as_ref(), [Value::Int(0), Value::Int(0), Value::Map(values)]
            if matches!(values.get("display_type"), Some(Value::Str(kind)) if kind.as_ref() == "dimension_expense")))
}

fn skip_generated_expenses(values: &mut ValueMap) {
    if let Some(Value::List(commands)) = values.get_mut("line_ids")
        && commands.iter().any(generated_expense)
    {
        *commands = commands
            .iter()
            .filter(|c| !generated_expense(c))
            .cloned()
            .collect();
    }
}

#[methods(AccountMove, addon = "account")]
impl AccountMove {
    #[method(override)]
    async fn copy_data(
        this: &RecordSet<AccountMove>,
        tx: &mut Transaction,
        defaults: Option<ValueMap>,
        sup: Super,
    ) -> Result<Vec<Option<ValueMap>>> {
        // User-supplied commands go through line create/write unchanged, including its
        // rejection of forged posting fields. Only filter the ORM's deep copy.
        let supplied_lines = defaults
            .as_ref()
            .is_some_and(|v| v.contains_key("line_ids"));
        let mut copies: Vec<Option<ValueMap>> =
            sup.call(tx, this.as_records(), (defaults,)).await?;
        if !supplied_lines {
            for values in copies.iter_mut().flatten() {
                skip_generated_expenses(values);
            }
        }
        Ok(copies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_expenses_are_not_inputs_to_the_duplicated_draft() {
        let command = |kind: &str| {
            let mut row = ValueMap::new();
            row.insert("display_type".into(), Value::str(kind));
            if kind == "product" {
                row.insert("bill_dimension_allocation".into(), Value::Json(Arc::new(
                    erp_sdk::serde_json::json!({"mode":"amount","rows":[{"accounts":[7],"value":"42.00"}]}),
                )));
            }
            Value::list([Value::Int(0), Value::Int(0), Value::Map(Arc::new(row))])
        };
        let kept = ["product", "line_note", "tax", "payment_term"].map(command);
        let mut input = ValueMap::new();
        input.insert(
            "line_ids".into(),
            Value::list(
                kept.iter()
                    .cloned()
                    .chain([command("dimension_expense"), command("dimension_expense")]),
            ),
        );
        skip_generated_expenses(&mut input);
        assert_eq!(input["line_ids"], Value::list(kept));
    }
}
