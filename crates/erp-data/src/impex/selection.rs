//! Look up method-backed choices once per exchange under the caller's field access and context.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use erp_fields::{Error, FieldType, Result, Value};
use erp_orm::{Records, Transaction};
use erp_registry::FieldSpec;

#[derive(Default, Debug, Clone)]
pub(super) struct Choices(HashMap<(&'static str, &'static str), Vec<(String, String)>>);

impl Choices {
    pub(super) async fn for_paths(
        records: &Records,
        tx: &mut Transaction,
        paths: &[Vec<String>],
    ) -> Result<Self> {
        let registry = records.env().registry();
        let mut requested = BTreeMap::<_, BTreeSet<_>>::new();
        for path in paths {
            let mut model = records.spec();
            for name in path {
                let name = name
                    .split_once('@')
                    .map_or(name.as_str(), |(field, _)| field);
                let Some(field) = model.field(name) else {
                    break;
                };
                if matches!(
                    field.ty,
                    FieldType::Selection {
                        method: Some(_),
                        ..
                    }
                ) {
                    requested.entry(model.name).or_default().insert(field.name);
                }
                let Some(next) = field.ty.comodel().and_then(|m| registry.model(m)) else {
                    break;
                };
                model = next;
            }
        }
        let mut result = Self::default();
        for (model, fields) in requested {
            let names: Vec<_> = fields.into_iter().collect();
            let descriptions = records
                .env()
                .records(model)?
                .fields_get(tx, Some(&names), Some(&["selection"]))
                .await?;
            for field in names {
                let desc = descriptions.get(field).ok_or_else(|| {
                    Error::access("Selection field is unavailable to this caller.")
                })?;
                let Some(Value::List(items)) = desc.get("selection") else {
                    return Err(Error::programming(format!(
                        "Missing choices for {model}.{field}"
                    )));
                };
                let mut pairs = Vec::with_capacity(items.len());
                for item in items.iter() {
                    if let Value::List(pair) = item
                        && let [Value::Str(key), Value::Str(label)] = pair.as_ref()
                    {
                        pairs.push((key.to_string(), label.to_string()));
                    } else {
                        return Err(Error::programming(format!(
                            "Invalid choices for {model}.{field}"
                        )));
                    }
                }
                result.0.insert((model, field), pairs);
            }
        }
        Ok(result)
    }

    pub(super) fn get<'a>(
        &'a self,
        model: &'static str,
        field: &'a FieldSpec,
    ) -> Result<&'a [(String, String)]> {
        if let FieldType::Selection {
            values: Some(items),
            method: None,
            ..
        } = &field.ty
        {
            return Ok(items);
        }
        self.0
            .get(&(model, field.name))
            .map(Vec::as_slice)
            .ok_or_else(|| {
                Error::programming(format!(
                    "Missing selection metadata for {model}.{}",
                    field.name
                ))
            })
    }
}
