// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pure calculation primitives. All money crosses the Luau boundary as exact decimal text.
use erp_sdk::prelude::*;
use erp_sdk::script::{
    HostError, LuauSandbox, PreparedScript, ScriptContext, ScriptError, ScriptLimits, ScriptValue,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[derive(Default)]
pub struct FormulaContext {
    pub wage: Decimal,
    pub net_so_far: Decimal,
    pub run_kind: String,
    pub date_from: String,
    pub date_to: String,
    pub inputs: BTreeMap<String, Decimal>,
    pub results: BTreeMap<String, Decimal>,
    pub categories: BTreeMap<String, Decimal>,
    pub parameters: BTreeMap<String, Decimal>,
    pub contract_values: BTreeMap<String, Decimal>,
    pub scheduled_hours: Decimal,
    pub scheduled_days: Decimal,
    pub worked_hours: Decimal,
    pub worked_days: Decimal,
    pub leave_hours: Decimal,
    pub unpaid_leave_hours: Decimal,
}
fn script_decimal(v: &ScriptValue) -> Result<Decimal> {
    match v {
        ScriptValue::String(value) => Decimal::from_str_exact(value)
            .map_err(|_| Error::validation("Payroll expects an exact decimal string.")),
        ScriptValue::Nil => Err(Error::validation(
            "A value that is not set (nil) was used as an amount.",
        )),
        _ => Err(Error::validation(
            "An amount must be an exact decimal string.",
        )),
    }
}
fn amount_map(values: &BTreeMap<String, Decimal>) -> ScriptValue {
    ScriptValue::Dict(
        values
            .iter()
            .map(|(k, v)| (k.clone(), ScriptValue::String(v.to_string())))
            .collect(),
    )
}
fn invalid_script(e: impl std::fmt::Display) -> Error {
    Error::validation(format!("Payroll formula failed: {e}"))
}
/// Where the formula reads a code of `table` that `known` does not have and gives no default (`or`).
// shortcut: this reads the text of the formula. A code that is put together while it runs is not
// found, and one in a branch that did not run is; let the sandbox record the reads if that misleads.
fn unset_codes<'a>(
    source: &'a str,
    table: &str,
    known: &BTreeMap<String, Decimal>,
) -> Vec<&'a str> {
    let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let read = |at: usize| {
        let line = source[..at].rsplit('\n').next().unwrap_or_default();
        if line.contains("--") || line.ends_with(|c| in_name(c) || c == '.') {
            return None;
        }
        let key = &source[at + table.len()..];
        let (code, after) = if let Some(key) = key.strip_prefix('.') {
            key.split_at(key.find(|c| !in_name(c)).unwrap_or(key.len()))
        } else {
            let key = key.strip_prefix('[')?.strip_prefix(['"', '\''])?;
            let (code, after) = key.split_once(['"', '\''])?;
            (code, after.strip_prefix(']')?)
        };
        let default = after.trim_start().strip_prefix("or");
        let default = default.is_some_and(|rest| !rest.starts_with(in_name));
        (!default && !known.contains_key(code)).then(|| &source[at..source.len() - after.len()])
    };
    let places = source.match_indices(table);
    places.filter_map(|(at, _)| read(at)).collect()
}
/// A formula can put pay into the text of an error, and a message must not show pay.
fn without_numbers(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_ascii_digit() {
            shown.push(c);
        } else if !shown.ends_with('#') {
            shown.push('#');
        }
    }
    shown
}
/// The amount for one employee, or why the formula gave none.
pub type Outcome = std::result::Result<Decimal, String>;

struct SalaryFormula<'a> {
    source: &'a str,
    program: PreparedScript,
    money: ScriptContext,
}

impl<'a> SalaryFormula<'a> {
    fn compile(source: &'a str) -> Result<Self> {
        if source.trim().is_empty() {
            return Err(Error::validation(
                "Enter Luau code that returns a payroll amount.",
            ));
        }
        let mut ctx = ScriptContext::new();
        for (name, op) in [
            (
                "add",
                Decimal::checked_add as fn(Decimal, Decimal) -> Option<Decimal>,
            ),
            ("sub", Decimal::checked_sub),
            ("mul", Decimal::checked_mul),
            ("div", Decimal::checked_div),
        ] {
            ctx.set_fn(&format!("money.{name}"), move |args| {
                let [left, right] = args else {
                    return Err(HostError::new("Two exact decimal arguments are required."));
                };
                let result = op(script_decimal(left)?, script_decimal(right)?)
                    .ok_or_else(|| HostError::new("Decimal overflow or division by zero."))?;
                Ok(ScriptValue::String(result.to_string()))
            })
            .map_err(invalid_script)?;
        }
        ctx.set_fn("money.cmp", |args| {
            let [a, b] = args else {
                return Err(HostError::new("Two exact decimals are required."));
            };
            Ok(ScriptValue::Int(
                match script_decimal(a)?.cmp(&script_decimal(b)?) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                },
            ))
        })
        .map_err(invalid_script)?;
        ctx.set_fn("money.round", |args| {
            let [amount, ScriptValue::Int(scale)] = args else {
                return Err(HostError::new("Expected a decimal and integer precision."));
            };
            let scale = u32::try_from(*scale)
                .ok()
                .filter(|n| *n <= 28)
                .ok_or_else(|| HostError::new("Invalid decimal precision."))?;
            Ok(ScriptValue::String(
                erp_sdk::money::Increment::new(Decimal::new(1, scale))?
                    .quantize(
                        script_decimal(amount)?,
                        erp_sdk::money::RoundingMode::HalfAwayFromZero,
                    )?
                    .to_string(),
            ))
        })
        .map_err(invalid_script)?;
        let limits = ScriptLimits::default()
            .with_steps(100_000)
            .map_err(invalid_script)?
            .with_time(Duration::from_millis(100))
            .map_err(invalid_script)?;
        let program = LuauSandbox::new(limits)
            // on the first line of the formula, so that a message counts its lines
            .prepare(&format!("math.randomseed(0); {source}"))
            .map_err(invalid_script)?;
        Ok(Self {
            source,
            program,
            money: ctx,
        })
    }

    /// An error of the formula itself, such as a time limit, stops the whole batch.
    fn eval(&self, data: &FormulaContext, show_numbers: bool) -> Result<Outcome> {
        let mut ctx = self.money.clone();
        for (name, value) in [
            ("wage", data.wage),
            ("net_so_far", data.net_so_far),
            ("scheduled_hours", data.scheduled_hours),
            ("scheduled_days", data.scheduled_days),
            ("worked_hours", data.worked_hours),
            ("worked_days", data.worked_days),
            ("leave_hours", data.leave_hours),
            ("unpaid_leave_hours", data.unpaid_leave_hours),
        ] {
            ctx.set_value(name, ScriptValue::String(value.to_string()))
                .map_err(invalid_script)?;
        }
        for (name, value) in [
            ("run_kind", &data.run_kind),
            ("date_from", &data.date_from),
            ("date_to", &data.date_to),
        ] {
            ctx.set_value(name, ScriptValue::String(value.clone()))
                .map_err(invalid_script)?;
        }
        ctx.set_value("inputs", amount_map(&data.inputs))
            .map_err(invalid_script)?;
        ctx.set_value("contract_values", amount_map(&data.contract_values))
            .map_err(invalid_script)?;
        ctx.set_value("parameters", amount_map(&data.parameters))
            .map_err(invalid_script)?;
        ctx.set_value("categories", amount_map(&data.categories))
            .map_err(invalid_script)?;
        ctx.set_value("results", amount_map(&data.results))
            .map_err(invalid_script)?;
        let (place, cause) = match self.program.eval(&ctx) {
            Ok(value) => match script_decimal(&value) {
                Ok(amount) => return Ok(Ok(amount)),
                Err(error) => ("result".to_owned(), error.to_string()),
            },
            Err(ScriptError::Host { function, source }) => (function, source.to_string()),
            Err(ScriptError::Type { path, message }) => {
                ("type error".to_owned(), format!("{path}: {message}"))
            }
            Err(ScriptError::Runtime { message, .. }) => {
                let position = message.strip_prefix("script:");
                match position.and_then(|text| text.split_once(": ")) {
                    Some((line, text)) => (format!("line {line}"), text.to_owned()),
                    None => ("runtime error".to_owned(), message),
                }
            }
            Err(error) => return Err(invalid_script(error)),
        };
        let cause = if show_numbers {
            cause
        } else {
            without_numbers(&cause)
        };
        let cause = cause.trim_end_matches('.');
        let mut text = format!("Payroll formula failed: {place}: {cause}.");
        if cause.contains("nil") {
            text.push_str(&self.not_set(data));
        }
        Ok(Err(text))
    }

    /// The codes that this employee does not have, and where to enter them.
    fn not_set(&self, data: &FormulaContext) -> String {
        let codes: BTreeSet<&str> = [
            ("contract_values", &data.contract_values),
            ("inputs", &data.inputs),
            ("parameters", &data.parameters),
            ("results", &data.results),
            ("categories", &data.categories),
        ]
        .into_iter()
        .flat_map(|(table, known)| unset_codes(self.source, table, known))
        .collect();
        if codes.is_empty() {
            return String::new();
        }
        let entry = if codes.iter().any(|code| code.starts_with("contract_values")) {
            " Enter contract values under Contract payroll values on the contract."
        } else {
            ""
        };
        let codes = codes.into_iter().collect::<Vec<_>>().join(", ");
        format!(" Not set: {codes}.{entry}")
    }

    fn chunk(&self, people: &[&FormulaContext]) -> Result<Vec<Outcome>> {
        let outcomes = people.iter().map(|context| self.eval(context, false));
        outcomes.collect()
    }
}

/// Evaluate a single rule for a preview. The sample holds no pay, so an error keeps its numbers.
pub fn formula(source: &str, data: &FormulaContext) -> Result<Decimal> {
    SalaryFormula::compile(source)?
        .eval(data, true)?
        .map_err(Error::validation)
}

// Long-running batches share a bounded number of additional CPU workers across the process.
static ACTIVE_WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct FormulaWorkers(usize);
impl FormulaWorkers {
    fn reserve(employee_count: usize) -> Self {
        use std::sync::atomic::Ordering;
        let requested = (employee_count / 128).saturating_sub(1);
        if requested == 0 {
            return Self(0);
        }
        let limit = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(6)
            .saturating_sub(1);
        let result = ACTIVE_WORKERS.fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
            (used < limit).then(|| used + requested.min(limit - used))
        });
        Self(result.map_or(0, |used| requested.min(limit - used)))
    }
}
impl Drop for FormulaWorkers {
    fn drop(&mut self) {
        ACTIVE_WORKERS.fetch_sub(self.0, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Compile once per rule. Each employee's result comes from a separate, resource-bounded VM.
pub fn formula_batch(source: &str, employees: &[&FormulaContext]) -> Result<Vec<Outcome>> {
    let formula = SalaryFormula::compile(source)?;
    let workers = FormulaWorkers::reserve(employees.len());
    if workers.0 == 0 {
        return formula.chunk(employees);
    }
    std::thread::scope(|scope| {
        let chunk_size = employees.len().div_ceil(workers.0 + 1);
        let (first, others) = employees.split_at(chunk_size);
        let handles = others
            .chunks(chunk_size)
            .map(|people| scope.spawn(|| formula.chunk(people)))
            .collect::<Vec<_>>();
        let mut values = Vec::with_capacity(employees.len());
        values.extend(formula.chunk(first)?);
        for handle in handles {
            values.extend(
                handle
                    .join()
                    .map_err(|_| Error::invariant("A payroll formula worker stopped."))??,
            );
        }
        Ok(values)
    })
}

/// Calendar-day monthly salary, with each covered month using its own denominator.
pub fn period_wage(wage: Decimal, start: Date, end: Date) -> Result<Decimal> {
    if start > end || i64::from(end.days()) - i64::from(start.days()) > 366 {
        return Err(Error::validation(
            "Choose a payroll period of up to one year.",
        ));
    }
    let mut cursor = start;
    let mut total = Decimal::ZERO;
    while cursor <= end {
        let (year, month, _) = cursor.ymd();
        let first = Date::from_ymd(year, month, 1)
            .ok_or_else(|| Error::validation("Invalid payroll month."))?;
        let next = if month == 12 {
            Date::from_ymd(year + 1, 1, 1)
        } else {
            Date::from_ymd(year, month + 1, 1)
        }
        .ok_or_else(|| Error::validation("Invalid next payroll month."))?;
        let days = (end.days().min(next.days() - 1) - cursor.days()) + 1;
        let earned = wage
            .checked_mul(Decimal::from(days))
            .and_then(|v| v.checked_div(Decimal::from(next.days() - first.days())))
            .ok_or_else(|| Error::validation("The payroll amount exceeds decimal precision."))?;
        total = total
            .checked_add(earned)
            .ok_or_else(|| Error::validation("Total wage exceeds decimal precision."))?;
        cursor = next;
    }
    Ok(total)
}
