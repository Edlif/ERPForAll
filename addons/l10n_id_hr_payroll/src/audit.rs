// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// Stored with the signed rule result. Keep private tax and insurance identifiers off payslips.
#[derive(Clone)]
pub(super) struct Audit(ValueMap);
impl Audit {
    pub fn new(code: &str, period: Date) -> Self {
        let source = match code {
            "ID_THR" => "https://www.peraturan.go.id/files/bn375-2016.pdf",
            "ID_OVERTIME" | "ID_PKWT" => "https://peraturan.go.id/id/pp-no-35-tahun-2021",
            "ID_PPH21_FINAL" | "ID_SEVERANCE_BASE" => {
                "https://www.pajak.go.id/id/peraturan/DVd7WmZdOM-68-tahun-2009"
            }
            "ID_JKN_EE" | "ID_JKN_ER" => "https://peraturan.go.id/id/perpres-no-64-tahun-2020",
            "ID_JKP" if period.to_string().as_str() < "2025-02-07" => {
                "https://peraturan.go.id/id/pp-no-37-tahun-2021"
            }
            "ID_JKP" => "https://peraturan.go.id/id/pp-no-6-tahun-2025",
            "ID_JP_EE" | "ID_JP_ER" => "https://peraturan.go.id/id/pp-no-45-tahun-2015",
            "ID_BPJS_BASE" | "ID_JHT_EE" | "ID_JHT_ER" | "ID_JKK" | "ID_JKM" => {
                "https://www.bpjsketenagakerjaan.go.id/penerima-upah.html"
            }
            _ => "https://jdih.kemenkeu.go.id/dok/pmk-168-tahun-2023/summary",
        };
        Self(ValueMap::from_iter([
            ("schedule_revision".into(), Value::str("ID-2026.12.1")),
            ("effective_period".into(), Value::str(period.to_string())),
            ("source".into(), Value::str(source)),
        ]))
    }
    pub fn integer(&mut self, key: &str, n: i64) {
        self.0.insert(key.into(), Value::Int(n));
    }
    pub fn text(&mut self, key: &str, s: &str) {
        self.0.insert(key.into(), Value::str(s));
    }
    pub fn flag(&mut self, key: &str, v: bool) {
        self.0.insert(key.into(), Value::Bool(v));
    }
    pub fn output(self, amount: i64) -> Value {
        Value::Map(Arc::new(ValueMap::from_iter([
            ("amount".into(), Value::str(amount.to_string())),
            ("audit".into(), Value::Map(Arc::new(self.0))),
        ])))
    }
}
