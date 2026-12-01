// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

/// Registry configuration. All changes pass through the operator methods and their audit receipt.
#[model(name = "ai.capability", description = "Assistant Tool or Skill", order = "name, key, id", constraints = [
    ("_identity", "UNIQUE(kind,key)", "The capability key must be unique within its kind."),
    ("_kind", "CHECK (kind IN ('tool','skill'))", "Unknown assistant capability kind.")
])]
pub struct AiCapability {
    #[field(char, readonly, size = 255, string = "Name")]
    pub name: Option<Arc<str>>,
    #[field(text, readonly)]
    pub description: Option<Arc<str>>,
    #[field(char, readonly, size = 255)]
    pub target: Option<Arc<str>>,
    #[field(char, readonly, size = 255, string = "Target Model")]
    pub target_model: Option<Arc<str>>,
    #[field(text, readonly, string = "Required Models")]
    pub read_models: Option<Arc<str>>,
    #[field(text, readonly, string = "Required Tools")]
    pub required_tools: Option<Arc<str>>,
    #[field(text, readonly, string = "Matching Phrases")]
    pub phrases: Option<Arc<str>>,
    #[field(text, readonly, string = "Instructions")]
    pub instructions: Option<Arc<str>>,
    #[field(selection, readonly, string = "Operation", selection = [
        ("tool", "Assistant tool"), ("read", "Read records"), ("write", "Change records"),
        ("destructive", "Destructive operation"), ("external", "External operation"),
        ("guidance", "Assistant guidance"), ("unavailable", "Unavailable")
    ])]
    pub effect: Option<Arc<str>>,
    #[field(selection, readonly, selection=[("builtin","Built-in"),("upload","Imported")])]
    pub source: Option<Arc<str>>,
    #[field(selection, readonly, selection=[("active","Published"),("draft","Draft"),("unavailable","Unavailable")])]
    pub state: Option<Arc<str>>,
    #[field(boolean, readonly, default = false)]
    pub catalog_visible: bool,
    #[field(
        boolean,
        compute = "_compute_company_policy",
        string = "Enabled for Company"
    )]
    pub enabled: bool,
    #[field(selection, compute = "_compute_company_policy", string = "Company Override",
        selection=[("inherit","Use global setting"),("enabled","Enabled"),("disabled","Disabled")])]
    pub override_mode: Option<Arc<str>>,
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
#[model(name = "ai.capability.audit", description = "Assistant Capability Audit", order = "id desc",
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
