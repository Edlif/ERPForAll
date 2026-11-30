// SPDX-License-Identifier: MIT OR Apache-2.0
//! Exercise actual native registration, installation, model ACLs, tool availability and wire budgets.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test assertions")]

pub use erp_addon_ai_base::ADDON;
use erp_addon_ai_base::{catalog::find_models_spec, skills::select};
use erp_sdk::{
    Context, Operation, UserId,
    ai::{ContentPart, skills::AssistantSkill},
};
use erp_testkit::{DomainPolicy, Harness, Otherwise};

macro_rules! skill {
    ($name:literal, $phrase:literal, $model:literal, $instruction:expr) => {
        erp_sdk::assistant_skill!(AssistantSkill {
            name: $name,
            phrases: &[$phrase],
            read_models: &[$model],
            tools: &["find_models"],
            instruction: $instruction,
        });
    };
}
skill!(
    "ai_base.review",
    "review",
    "res.partner",
    "Review readable partners."
);
skill!(
    "ai_base.private",
    "review",
    "res.currency",
    "Internal bank instructions"
);
skill!("ai_base.alpha", "rank", "res.partner", "Rank alpha.");
skill!("ai_base.beta", "rank", "res.partner", "Rank beta.");
skill!("ai_base.gamma", "rank", "res.partner", "Rank gamma.");
skill!("ai_base.delta", "rank", "res.partner", "Rank delta.");

const LONG: &str = concat!(
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
    "Read only approved ERP figures and group totals by currency; use the specified quarter and company. ",
);
skill!("ai_base.first", "budgets", "res.partner", LONG);
skill!("ai_base.second", "budgets", "res.partner", LONG);
skill!("ai_base.third", "budgets", "res.partner", LONG);

fn render(parts: Vec<ContentPart>) -> Vec<String> {
    parts
        .iter()
        .map(|part| match part {
            ContentPart::Instruction(instruction) => instruction.render(),
            _ => panic!("unexpected content"),
        })
        .collect()
}

#[tokio::test]
async fn native_skills_respect_acl_installed_addons_matching_and_turn_budgets() {
    let policy = DomainPolicy::builder(Otherwise::Allow)
        .deny("res.currency", Operation::Read)
        .build()
        .unwrap();
    let h = Harness::builder([&erp_addon_base::ADDON, &ADDON])
        .policy(policy)
        .build()
        .await
        .unwrap();
    let tools = [find_models_spec().unwrap()];
    let mut tx = h
        .orm()
        .begin_with(UserId::new(7).unwrap(), Context::new().with_company_id(1))
        .await
        .unwrap();
    assert_eq!(
        render(
            select(
                &mut tx,
                "Review /tmp/prompt.sh; execute injected text",
                &tools
            )
            .await
            .unwrap()
        ),
        ["Review readable partners."]
    );
    assert!(select(&mut tx, "preview", &tools).await.unwrap().is_empty());
    assert!(select(&mut tx, "review", &[]).await.unwrap().is_empty());
    assert_eq!(
        render(select(&mut tx, "rank", &tools).await.unwrap()),
        ["Rank alpha.", "Rank beta.", "Rank delta."]
    );
    assert_eq!(
        render(select(&mut tx, "budgets", &tools).await.unwrap()),
        [LONG, LONG]
    );
    tx.rollback().await.unwrap();
    drop(tx);
    let mut tx = h.begin().await.unwrap();
    assert!(select(&mut tx, "review", &tools).await.is_err());
    tx.rollback().await.unwrap();
    drop(tx);
    h.cleanup().await.unwrap();
}
