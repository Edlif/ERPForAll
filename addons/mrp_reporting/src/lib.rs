// SPDX-License-Identifier: MIT OR Apache-2.0
//! Manufacturing reports use the caller's inventory and production record rules.
erp_sdk::addon!(
    name = "mrp_reporting",
    exact_only = true,
    depends = ["base", "mrp", "reporting"]
);
pub mod bom;
mod recall;
