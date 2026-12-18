// SPDX-License-Identifier: MIT OR Apache-2.0
//! Preserve complete observations, never edit a number out of a claim. A line
//! break can occur between a number and its unit, so join soft wraps first.
use super::qualitative;

fn safe(sentence: &str) -> bool {
    if !sentence.starts_with(char::is_uppercase)
        || sentence.len() > 480
        || !sentence
            .chars()
            .all(|c| c.is_ascii_alphabetic() || " .,?!'’()–—-".contains(c))
        || !qualitative(sentence)
    {
        return false;
    }
    // Amounts can be expressed entirely in words. A trailing connector can
    // also indicate a value broken across a paragraph or a Markdown block.
    const QUANTIFIED: &str = "rp idr usd eur rupiah dolar dollars sejuta semiliar sepertiga seperempat seperlima puluhan ratusan ribuan jutaan miliaran berlipat kali persentase percentage tripled quadrupled halved quarter times dozen third fourth hundreds thousands millions";
    const INCOMPLETE: &str = "sebesar sebanyak senilai sejumlah berjumlah menjadi mencapai sekitar sehingga dari hingga sejak by from to at about around reached of";
    let mut count = 0;
    let mut last = "";
    let lowercase = sentence.to_ascii_lowercase();
    for word in lowercase
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
    {
        if QUANTIFIED.split_ascii_whitespace().any(|w| w == word) {
            return false;
        }
        count += 1;
        last = word;
    }
    count >= 3 && !INCOMPLETE.split_ascii_whitespace().any(|w| w == last)
}

/// Empty when the provider supplied no safe standalone interpretation.
pub(super) fn interpretation(raw: &str, id: bool) -> String {
    let mut kept = Vec::new();
    let mut paragraph = String::new();
    let mut fenced = false;
    for line in raw.lines().chain([""]) {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        let bullet = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "));
        let skip = fenced
            || line.is_empty()
            || line.starts_with(['#', '>', '~'])
            || line.contains(['|', '`', '<', '>', '[', ']'])
            || line.trim_end_matches('*').ends_with(':');
        if skip || bullet.is_some() {
            for sentence in paragraph.split_inclusive(['.', '!', '?']) {
                let sentence = sentence.trim();
                if safe(sentence) && !kept.iter().any(|s| s == sentence) {
                    kept.push(sentence.to_owned());
                    if kept.len() == 3 {
                        break;
                    }
                }
            }
            paragraph.clear();
            if kept.len() == 3 {
                break;
            }
        }
        if !skip {
            let prose = bullet.unwrap_or(line).replace("**", "").replace("__", "");
            paragraph.push_str(&prose);
            paragraph.push(' ');
        }
    }
    if kept.is_empty() {
        return String::new();
    }
    let heading = if id {
        "Analisis AI"
    } else {
        "AI interpretation"
    };
    format!("\n\n**{heading}**\n\n{}", kept.join(" "))
}
