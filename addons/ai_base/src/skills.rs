// SPDX-License-Identifier: MIT OR Apache-2.0
//! Select a bounded set of reviewed addon instructions under the current user's real authority.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

use erp_sdk::{
    access::Operation,
    ai::{
        ContentPart, Instruction, ToolSpec,
        skills::{AssistantSkill, SKILL_SLOT},
    },
    extensions,
    prelude::*,
};

erp_sdk::assistant_skill!(AssistantSkill {
    name: "ai_base.knowledge_graph",
    phrases: &[
        "field relasi",
        "kategori produk",
        "model fields",
        "product category",
        "relasi",
        "relationship"
    ],
    read_models: &["product.template"],
    tools: &["describe_model", "read_relation"],
    instruction: "Inspect readable field metadata before following a relation. Use the declared target and the active company's authorization. A genuinely empty product category is Tanpa kategori; an absent product is Tanpa produk. If classification is unavailable, report the limitation without including hidden information.",
});

const MAX_SELECTED: usize = 3;
const MAX_DECLARATIONS: usize = 1024;
const PROMPT_BYTES: usize = 1800;
const MAX_INSTRUCTION: usize = 900;
pub(crate) const MAX_PERMISSION_CHECKS: usize = 64;
type Entry = (&'static str, &'static AssistantSkill);

struct Phrase {
    addon: &'static str,
    skill: &'static AssistantSkill,
    words: Vec<&'static str>,
}

type Catalog = BTreeMap<&'static str, Vec<Phrase>>;

fn index(entries: &[Entry]) -> Result<Catalog> {
    if entries.len() > MAX_DECLARATIONS {
        return Err(Error::programming(
            "Assistant skill catalog exceeds 1024 declarations.",
        ));
    }
    let mut catalog = Catalog::new();
    let mut names = BTreeSet::new();
    for &(addon, skill) in entries {
        let qualified = skill.name.split_once('.').is_some_and(|(prefix, key)| {
            prefix == addon
                && !key.is_empty()
                && key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        });
        if !qualified
            || !names.insert(skill.name)
            || skill.name.len() > 120
            || skill.instruction.trim().is_empty()
            || skill.instruction.len() > MAX_INSTRUCTION
            || skill.phrases.is_empty()
            || skill.phrases.len() > 32
            || skill.phrases.iter().any(|phrase| {
                phrase.is_empty() || phrase.len() > 80 || normalize(phrase) != **phrase
            })
            || skill.read_models.is_empty()
            || skill.read_models.len() > 8
            || skill.read_models.contains(&"")
            || skill.tools.is_empty()
            || skill.tools.len() > 8
            || skill.tools.contains(&"")
        {
            return Err(Error::programming(format!(
                "Invalid or duplicate assistant skill '{}'.",
                skill.name
            )));
        }
        for phrase in skill.phrases {
            let words: Vec<_> = phrase.split_whitespace().collect();
            catalog.entry(words[0]).or_default().push(Phrase {
                addon,
                skill,
                words,
            });
        }
    }
    Ok(catalog)
}

fn normalize(value: &str) -> String {
    value
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

// The immutable index narrows ordinary turns to matching first words before any ORM access.
fn ranked(
    catalog: &Catalog,
    question: &str,
    installed: &BTreeSet<&str>,
    tools: &BTreeSet<&str>,
) -> Vec<&'static AssistantSkill> {
    let normalized = normalize(question);
    let words: Vec<_> = normalized.split_whitespace().collect();
    let mut scores = BTreeMap::new();
    let mut matched = BTreeSet::new();
    for (i, first) in words.iter().enumerate() {
        let Some(phrases) = catalog.get(first) else {
            continue;
        };
        for phrase in phrases {
            let skill = phrase.skill;
            if words[i..].starts_with(&phrase.words)
                && installed.contains(phrase.addon)
                && skill.tools.iter().all(|tool| tools.contains(tool))
                && matched.insert((skill.name, phrase.words.as_slice()))
            {
                scores.entry(skill.name).or_insert((0, skill)).0 += phrase.words.len();
            }
        }
    }
    let mut candidates: Vec<_> = scores.into_values().collect();
    candidates.sort_unstable_by(|(a, lhs), (b, rhs)| b.cmp(a).then_with(|| lhs.name.cmp(rhs.name)));
    candidates.into_iter().map(|(_, skill)| skill).collect()
}

/// Instructions for this chat turn only. The compiled catalog is shared, access decisions are fresh.
///
/// # Errors
/// Rejects callers outside normal company-scoped interactive access, invalid declarations and
/// failed access checks. Uninstalled addons and unreadable domains contribute no prompt text.
pub async fn select(
    tx: &mut Transaction,
    question: &str,
    offered: &[ToolSpec],
) -> Result<Vec<ContentPart>> {
    let effective = crate::capabilities::effective(tx).await?;
    select_with_effective(tx, question, offered, &effective).await
}

/// Select native skills using the capability policy snapshot already loaded for the turn.
///
/// # Errors
/// Returns the same access and catalog errors as [`select`].
pub async fn select_with_effective(
    tx: &mut Transaction,
    question: &str,
    offered: &[ToolSpec],
    effective: &crate::capabilities::Effective,
) -> Result<Vec<ContentPart>> {
    static CATALOG: OnceLock<Result<Catalog>> = OnceLock::new();
    let catalog = CATALOG
        .get_or_init(|| index(&extensions::items::<AssistantSkill>(SKILL_SLOT)?))
        .as_ref()
        .map_err(Clone::clone)?;
    let env = tx.env();
    if !crate::ordinary_user(&env) || env.company()?.is_none() {
        return Err(Error::access(
            "Assistant skills require an ordinary user with an active company.",
        ));
    }
    let installed = env.registry().addons().iter().map(|a| a.name).collect();
    let tools = offered.iter().map(|spec| spec.name().as_str()).collect();
    let mut candidates = ranked(catalog, question, &installed, &tools);
    candidates.retain(|s| effective.enabled("skill", s.name));
    authorized(tx, candidates, MAX_PERMISSION_CHECKS).await
}

async fn authorized(
    tx: &mut Transaction,
    candidates: Vec<&AssistantSkill>,
    max_checks: usize,
) -> Result<Vec<ContentPart>> {
    let env = tx.env();
    let mut selected = Vec::new();
    let mut remaining = PROMPT_BYTES;
    let mut readable = BTreeMap::new();
    'candidates: for skill in candidates {
        if skill.instruction.len() > remaining {
            continue;
        }
        let mut allowed = true;
        for &model in skill.read_models {
            if readable.len() == max_checks && !readable.contains_key(model) {
                // A broad question still reaches normal chat with the already authorized guidance.
                break 'candidates;
            }
            let accessible = match readable.entry(model) {
                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    *entry.insert(env.records(model)?.has_access(tx, Operation::Read).await?)
                }
            };
            if !accessible {
                allowed = false;
                break;
            }
        }
        if allowed {
            remaining -= skill.instruction.len();
            selected.push(ContentPart::Instruction(Instruction::from_static(
                skill.instruction,
            )));
            if selected.len() == MAX_SELECTED {
                break;
            }
        }
    }
    Ok(selected)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    static SALES: AssistantSkill = AssistantSkill {
        name: "sale.order_analysis",
        phrases: &["sales", "sales order"],
        read_models: &["sale.order"],
        tools: &["aggregate_records"],
        instruction: "Group sales by currency.",
    };

    #[test]
    fn installed_domain_and_offered_tool_are_both_required() {
        let entries = index(&[("sale", &SALES)]).unwrap();
        let installed = BTreeSet::from(["sale"]);
        let tools = BTreeSet::from(["aggregate_records"]);
        assert_eq!(
            ranked(&entries, "SALES, bulan ini?", &installed, &tools).len(),
            1
        );
        assert!(ranked(&entries, "sales order", &BTreeSet::new(), &tools).is_empty());
        assert!(ranked(&entries, "sales order", &installed, &BTreeSet::new()).is_empty());
        assert!(ranked(&entries, "wholesales", &installed, &tools).is_empty());
    }

    #[tokio::test]
    async fn repeated_models_share_one_permission_check_and_broad_queries_are_bounded() {
        use erp_testkit::{DomainPolicy, Harness, Otherwise};
        let policy = DomainPolicy::builder(Otherwise::Allow)
            .deny("res.currency", Operation::Read)
            .build()
            .unwrap();
        let h = Harness::builder([&erp_addon_base::ADDON, &crate::ADDON])
            .policy(policy)
            .build()
            .await
            .unwrap();
        let mut tx = h
            .orm()
            .begin_with(
                erp_sdk::UserId::new(7).unwrap(),
                erp_sdk::Context::new().with_company_id(1),
            )
            .await
            .unwrap();
        let permitted = AssistantSkill {
            read_models: &["res.partner"],
            ..SALES
        };
        let repeated = AssistantSkill {
            read_models: &["res.partner"],
            instruction: "Second permitted guide.",
            ..SALES
        };
        let restricted = AssistantSkill {
            read_models: &["res.currency"],
            ..SALES
        };
        let another_domain = AssistantSkill {
            read_models: &["res.company"],
            instruction: "Skip the extra domain.",
            ..SALES
        };
        let selected = authorized(
            &mut tx,
            vec![&permitted, &restricted, &repeated, &another_domain],
            2,
        )
        .await
        .unwrap();
        assert_eq!(
            selected,
            [
                ContentPart::Instruction(Instruction::from_static(permitted.instruction)),
                ContentPart::Instruction(Instruction::from_static(repeated.instruction)),
            ]
        );
        tx.rollback().await.unwrap();
        drop(tx);
        h.cleanup().await.unwrap();
    }

    #[test]
    fn duplicated_or_misowned_skills_cannot_enter_the_catalog() {
        assert!(index(&[("sale", &SALES), ("sale", &SALES)]).is_err());
        assert!(index(&[("stock", &SALES)]).is_err());
        assert!(index(&[("sale", &SALES)]).is_ok());
        let too_many = vec![("sale", &SALES); MAX_DECLARATIONS + 1];
        assert_eq!(
            index(&too_many).err().unwrap().message(),
            "Assistant skill catalog exceeds 1024 declarations."
        );
    }
}
