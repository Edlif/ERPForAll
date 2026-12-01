// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

/// Registry configuration. All changes pass through the operator methods and their audit receipt.
#[model(name = "ai.capability", description = "Assistant Tool or Skill", constraints = [
    ("_identity", "UNIQUE(kind,key)", "The capability key must be unique within its kind."),
    ("_kind", "CHECK (kind IN ('tool','skill'))", "Unknown assistant capability kind.")
])]
pub struct AiCapability {
    #[field(char, required = true, size = 10)]
    pub kind: Option<Arc<str>>,
    #[field(char, required = true, size = 255)]
    pub key: Option<Arc<str>>,
    #[field(boolean, required = true, default = false)]
    pub default_enabled: bool,
    #[field(integer, required = true, default = 0)]
    pub version: i32,
    #[field(integer, required = true, default = 0)]
    pub draft_version: i32,
    #[field(json)]
    pub definition: Option<serde_json::Value>,
    #[field(json)]
    pub draft: Option<serde_json::Value>,
}

#[model(name = "ai.capability.company", description = "Company Assistant Capability Setting",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"), constraints = [
    ("_identity", "UNIQUE(capability_id,company_id)", "Each company has one override for the capability.")
])]
struct AiCapabilityCompany {
    #[field(
        many2one,
        comodel = "ai.capability",
        required = true,
        ondelete = "cascade",
        index = true
    )]
    capability_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "cascade"
    )]
    company_id: Option<RecId>,
    #[field(boolean, required = true)]
    enabled: bool,
}

/// Immutable receipts; application RPC cannot edit or delete an event.
#[model(name = "ai.capability.audit", description = "Assistant Capability Audit",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"))]
struct AiCapabilityAudit {
    #[field(
        many2one,
        comodel = "ai.capability",
        required = true,
        ondelete = "restrict",
        index = true
    )]
    capability_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.users",
        required = true,
        ondelete = "restrict"
    )]
    actor_id: Option<RecId>,
    #[field(char, required = true, size = 16)]
    action: Option<Arc<str>>,
    #[field(integer, required = true)]
    version: i32,
    #[field(boolean, required = true)]
    default_enabled: bool,
    #[field(char, required = true, size = 16)]
    override_mode: Option<Arc<str>>,
    #[field(datetime, required = true)]
    occurred_at: Option<DateTime>,
}
