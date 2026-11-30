// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::ai::skills::AssistantSkill;

erp_sdk::assistant_skill!(AssistantSkill {
    name: "purchase.order_analysis",
    phrases: &[
        "purchase",
        "purchases",
        "purchasing",
        "pembelian",
        "purchase order",
        "purchase orders",
        "pesanan pembelian"
    ],
    read_models: &["purchase.order"],
    tools: &["aggregate_records", "search_records"],
    instruction: include_str!("../skills/order_analysis/SKILL.md"),
});
