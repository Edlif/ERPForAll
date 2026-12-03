// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

pub(super) struct Payment {
    pub account: String,
    pub bank: String,
    pub name: String,
    pub reference: String,
    pub amount: Decimal,
}
#[derive(Clone, Copy)]
pub(super) enum Channel {
    Cuz,
    Kopra,
}
impl Channel {
    pub fn parse(v: &str) -> Result<Self> {
        match v {
            "bsi" => Ok(Self::Cuz),
            "mandiri" => Ok(Self::Kopra),
            _ => Err(Error::validation("Choose BSI CUZ or Mandiri Kopra.")),
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Cuz => "txt",
            Self::Kopra => "csv",
        }
    }
}
fn numeric_account(s: &str) -> bool {
    (5..=34).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}
fn record(fields: &[&str], separator: char, quote: bool, out: &mut String) -> Result<()> {
    for (i, v) in fields.iter().enumerate() {
        if v.chars().any(char::is_control) || v.trim_start().starts_with(['=', '+', '-', '@']) {
            return Err(Error::validation(
                "A bank export field contains a control character or formula prefix.",
            ));
        }
        if i != 0 {
            out.push(separator);
        }
        if v.contains([separator, '"']) {
            if !quote {
                return Err(Error::validation(
                    "A BSI CUZ field contains an unsupported delimiter.",
                ));
            }
            out.push('"');
            out.push_str(&v.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(v);
        }
    }
    out.push_str("\r\n");
    Ok(())
}
pub(super) fn validate_beneficiary(
    channel: Channel,
    name: &str,
    bank: &str,
    account: &str,
) -> Result<()> {
    if !numeric_account(account)
        || name.trim().is_empty()
        || bank.len() != 3
        || !bank.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(Error::validation(
            "Verify the beneficiary name, bank code and numeric account.",
        ));
    }
    if matches!(channel, Channel::Cuz) && bank != "451" {
        return Err(Error::validation(
            "The CUZ in-house payroll profile requires BSI bank code 451.",
        ));
    }
    let (separator, quote) = match channel {
        Channel::Cuz => ('|', false),
        Channel::Kopra => (',', true),
    };
    record(&[name], separator, quote, &mut String::new())
}
pub(super) fn render(
    channel: Channel,
    date: Date,
    file_id: &str,
    source: &str,
    payments: &[Payment],
) -> Result<(Vec<u8>, Decimal)> {
    if payments.is_empty() {
        return Err(Error::validation("This channel has no payable slips."));
    }
    if !numeric_account(source) {
        return Err(Error::validation(
            "Enter the numeric debit account from the bank profile.",
        ));
    }
    if matches!(channel, Channel::Cuz)
        && (file_id.is_empty()
            || file_id.len() > 64
            || !file_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
    {
        return Err(Error::validation(
            "Enter the File ID issued by the CUZ portal.",
        ));
    }
    let mut total = Decimal::ZERO;
    for p in payments {
        validate_beneficiary(channel, &p.name, &p.bank, &p.account)?;
        if p.amount <= Decimal::ZERO || !p.amount.fract().is_zero() {
            return Err(Error::validation(format!(
                "Verify the positive whole-rupiah amount on {}.",
                p.reference
            )));
        }
        total = total
            .checked_add(p.amount)
            .ok_or_else(|| Error::validation("Bank export total is too large."))?;
    }
    let date = date.to_string().replace('-', "");
    let count = payments.len().to_string();
    let sum = total.normalize().to_string();
    let mut out = String::new();
    match channel {
        Channel::Cuz => {
            record(
                &["H", file_id, &date, source, &count, "IDR", &sum],
                '|',
                false,
                &mut out,
            )?;
            for p in payments {
                record(
                    &[
                        "D",
                        &p.account,
                        "IDR",
                        &p.amount.normalize().to_string(),
                        &p.reference,
                        &p.name,
                    ],
                    '|',
                    false,
                    &mut out,
                )?;
            }
        }
        Channel::Kopra => {
            record(&["P", &date, source, &count, &sum], ',', true, &mut out)?;
            for p in payments {
                record(
                    &[
                        &p.account,
                        &p.name,
                        "IDR",
                        &p.amount.normalize().to_string(),
                        &p.bank,
                        &p.reference,
                    ],
                    ',',
                    true,
                    &mut out,
                )?;
            }
        }
    }
    Ok((out.into_bytes(), total))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use super::*;
    fn row() -> Payment {
        Payment {
            account: "00123456".into(),
            bank: "451".into(),
            name: "Test, A".into(),
            reference: "PAY-1".into(),
            amount: Decimal::from(101),
        }
    }
    #[test]
    fn cuz_preserves_zeroes_and_kopra_quotes_csv() {
        let d = Date::parse_odoo("2026-03-14").unwrap();
        let (b, total) = render(Channel::Cuz, d, "F123", "000001", &[row()]).unwrap();
        assert_eq!(total, Decimal::from(101));
        assert_eq!(
            b,
            b"H|F123|20260314|000001|1|IDR|101\r\nD|00123456|IDR|101|PAY-1|Test, A\r\n"
        );
        let (b, _) = render(Channel::Kopra, d, "", "000001", &[row()]).unwrap();
        assert_eq!(
            b,
            b"P,20260314,000001,1,101\r\n00123456,\"Test, A\",IDR,101,451,PAY-1\r\n"
        );
    }
    #[test]
    fn reject_missing_id_wrong_currency_precision_and_unsafe_fields() {
        let d = Date::parse_odoo("2026-03-14").unwrap();
        assert!(render(Channel::Cuz, d, "", "000001", &[row()]).is_err());
        for s in ["A\nB", "=SUM(1)", "A|B"] {
            let mut p = row();
            p.name = s.into();
            assert!(render(Channel::Cuz, d, "123", "000001", &[p]).is_err());
        }
        let mut p = row();
        p.amount = Decimal::new(125, 1);
        assert!(render(Channel::Kopra, d, "", "000001", &[p]).is_err());
    }
}
