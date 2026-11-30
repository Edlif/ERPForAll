// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::ai::skills::AssistantSkill;

erp_sdk::assistant_skill!(AssistantSkill {
    name: "account.receivables",
    phrases: &[
        "receivable",
        "receivables",
        "invoice",
        "invoices",
        "piutang",
        "faktur",
        "tagihan pelanggan",
        "overdue invoices"
    ],
    read_models: &["account.move"],
    tools: &["aggregate_records", "search_records"],
    instruction: include_str!("../skills/receivables/SKILL.md"),
});
