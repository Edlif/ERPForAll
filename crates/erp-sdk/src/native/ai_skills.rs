// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reviewed, native-addon guidance for the interactive assistant.

/// A skill supplies a static instruction when a matching request can use all its models and tools.
/// The addon host selects eligible skills; declaring a skill grants no tool or record access.
#[derive(Debug)]
pub struct AssistantSkill {
    /// Stable technical name, qualified by the contributing addon, e.g. `sale.order_analysis`.
    pub name: &'static str,
    /// Lowercase words or phrases used to identify a relevant question.
    pub phrases: &'static [&'static str],
    /// Models for which the current caller must have read access.
    pub read_models: &'static [&'static str],
    /// Already offered native tools needed by this skill.
    pub tools: &'static [&'static str],
    /// Reviewed static text. No runtime input, files, scripts or callbacks are loaded.
    pub instruction: &'static str,
}

/// Extension slot for native assistant skill declarations.
pub const SKILL_SLOT: &str = "ai_base.assistant_skill";

/// Contribute a static `AssistantSkill` from the declaring native addon.
#[macro_export]
#[allow(
    clippy::crate_in_macro_def,
    reason = "the invoking addon crate owns the generated ADDON descriptor"
)]
macro_rules! assistant_skill {
    ($skill:expr) => {
        const _: () = {
            static SKILL: $crate::ai::skills::AssistantSkill = $skill;
            #[$crate::__private::linkme::distributed_slice($crate::extensions::EXTENSIONS)]
            #[linkme(crate = $crate::__private::linkme)]
            static CONTRIBUTION: $crate::extensions::Extension = $crate::extensions::Extension::new(
                $crate::ai::skills::SKILL_SLOT,
                crate::ADDON.name,
                &SKILL,
            );
        };
    };
}
