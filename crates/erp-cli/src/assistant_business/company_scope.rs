// SPDX-License-Identifier: MIT OR Apache-2.0
//! Recognize an explicit group scope on the current human message before offering a broader read.
pub(crate) const CONSOLIDATED_SALES: &str = "sale.order.consolidated_sales_summary";

const EXCLUSIONS: &[&str] = &[
    "not",
    "no",
    "don",
    "exclude",
    "excluding",
    "except",
    "excepting",
    "without",
    "omit",
    "only",
    "jangan",
    "bukan",
    "kecuali",
    "selain",
    "tanpa",
    "hanya",
    "saja",
    "terkecuali",
];
const MONTHS: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "januari",
    "februari",
    "maret",
    "mei",
    "juni",
    "juli",
    "agustus",
    "oktober",
    "desember",
];

fn terminal_period(words: &[&str]) -> bool {
    let words = match words {
        [rest @ .., "please" | "ya" | "dong" | "bro"] => rest,
        _ => words,
    };
    // A request for a table can follow the reporting period. Only strip exact
    // display phrases so that a company or geographic restriction still applies.
    let mut remainder = words.to_vec();
    // Fixed presentation phrases can appear before or after the period.
    // Retain every other word so geographic and company restrictions cannot disappear.
    for phrase in [
        &["di", "chat", "dan", "canvas"][..],
        &["in", "chat", "and", "canvas"],
        &["di", "canvas"],
        &["di", "chat"],
        &["in", "chat"],
        &["in", "canvas"],
        &["dalam", "bentuk", "tabel"],
        &["dalam", "tabel"],
        &["sebagai", "tabel"],
        &["as", "a", "table"],
        &["in", "a", "table"],
    ] {
        if let Some(index) = remainder
            .windows(phrase.len())
            .position(|part| part == phrase)
        {
            remainder.drain(index..index + phrase.len());
        }
    }
    let words = remainder.as_slice();
    let words = match words {
        ["i", "can", "access", rest @ ..]
        | ["yang", "bisa" | "dapat", "saya", "akses", rest @ ..]
        | ["yang", "saya", "akses", rest @ ..] => rest,
        _ => words,
    };
    let words = match words {
        ["in" | "for" | "during" | "pada" | "untuk", rest @ ..] => rest,
        _ => words,
    };
    match words {
        [] | ["today" | "yesterday"] | ["hari", "ini"] => true,
        [
            "this" | "last" | "next",
            "month" | "quarter" | "year" | "week",
        ]
        | [
            "bulan" | "tahun" | "kuartal" | "minggu",
            "ini" | "lalu" | "depan",
        ] => true,
        [month, year] | ["bulan", month, year] => {
            MONTHS.contains(month) && year.len() == 4 && year.parse::<u16>().is_ok()
        }
        [year] => year.len() == 4 && year.parse::<u16>().is_ok(),
        _ => false,
    }
}

pub(super) fn all_companies(question: &str) -> bool {
    let lower = question.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if words.iter().any(|w| EXCLUSIONS.contains(w)) {
        return false;
    }
    for (index, word) in words.iter().enumerate() {
        let tail = &words[index + 1..];
        let broad = match *word {
            "all" | "every" | "semua" | "seluruh" | "setiap" | "lintas" | "antar" | "per"
            | "by" => true,
            "across" => matches!(tail.first(), Some(&"my" | &"our")),
            _ => false,
        };
        if !broad {
            continue;
        }
        let company = tail.iter().position(|w| {
            !matches!(
                *w,
                "my" | "our" | "the" | "of" | "assigned" | "authorized" | "accessible"
            )
        });
        let Some((company, after)) = company.and_then(|i| tail[i..].split_first()) else {
            continue;
        };
        if matches!(
            *company,
            "company" | "companies" | "perusahaan" | "entitas" | "pt"
        ) && terminal_period(after)
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod tests {
    #[test]
    fn only_explicit_company_scope_opens_the_consolidated_action() {
        for q in [
            "mau tanya bro, sales kita gimana bulan ini dari seluruh perusahaan?",
            "sales lintas-perusahaan",
            "buat grafik sales per perusahaan November 2026 di chat dan canvas",
            "grafik sales per perusahaan di chat dan canvas untuk November 2026",
            "sales by company for November 2026 in chat and canvas",
            "all my accessible companies",
            "all companies I can access",
            "seluruh perusahaan yang bisa saya akses bulan ini",
            "sales across all our companies this month",
            "sales for every company",
            "sales across our companies",
            "sales for all companies in December 2026",
            "sales seluruh perusahaan pada bulan Desember 2026",
            "tampilkan sales seluruh perusahaan bulan ini dalam bentuk tabel di chat",
            "show sales for all companies this month as a table in chat",
        ] {
            assert!(super::all_companies(q), "{q}");
        }
        for q in [
            "all sales for my company",
            "sales bulan ini",
            "jangan cek semua perusahaan",
            "not across all companies",
            "semua perusahaan? perusahaan ini saja",
            "semuaperusahaan",
            "grafik sales per perusahaan di Jakarta di chat dan canvas",
            "sales by company for November 2026 except retail",
            "sales across the companies A and B",
            "all companies except Subsidiary B",
            "don't show sales from all companies",
            "all companies in the EU",
            "seluruh perusahaan yang ada di Jakarta",
            "sales for all companies this month in the Jakarta division",
            "sales seluruh perusahaan di Jakarta dalam tabel di chat",
        ] {
            assert!(!super::all_companies(q), "{q}");
        }
    }
}
