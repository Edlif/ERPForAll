// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::ai::skills::AssistantSkill;

erp_sdk::assistant_skill!(AssistantSkill {
    name: "sale.order_analysis",
    phrases: &[
        "sales",
        "sale order",
        "sales order",
        "penjualan",
        "omzet",
        "omset",
        "quote",
        "quotes",
        "pesanan penjualan",
        "quotation",
        "quotations",
        "penawaran",
        "expiring quotes",
        "expiring quotations"
    ],
    read_models: &["sale.order"],
    tools: &["aggregate_records", "search_records", "find_actions"],
    instruction: include_str!("../skills/order_analysis/SKILL.md"),
});
