// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::ai::skills::AssistantSkill;

erp_sdk::assistant_skill!(AssistantSkill {
    name: "stock.transfer_tracking",
    phrases: &[
        "delivery",
        "deliveries",
        "shipment",
        "shipments",
        "pengiriman",
        "penerimaan barang",
        "stock transfer",
        "transfer stok"
    ],
    read_models: &["stock.picking"],
    tools: &["search_records"],
    instruction: include_str!("../skills/transfer_tracking/SKILL.md"),
});
