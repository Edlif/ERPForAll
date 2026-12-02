// SPDX-License-Identifier: MIT OR Apache-2.0
//! The registry loads native declarations in file order within each addon.
//! Declare the shared accounting mixin before its asset, budget and consolidation subclasses.
use erp_sdk::prelude::*;

/// Shared by models used exclusively by an optional accounting feature. Historical records
/// remain readable under the existing ACL. Internal module data may provision examples.
#[model(
    name = "account.optional.feature.mixin",
    description = "Optional Accounting Feature",
    kind = "abstract"
)]
pub struct AccountingFeatureMixin {}
