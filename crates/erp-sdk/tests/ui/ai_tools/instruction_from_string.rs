// SPDX-License-Identifier: MIT OR Apache-2.0
//! An `Instruction` cannot be converted from a runtime `String`.
use erp_sdk::ai::Instruction;

fn requires_from_string<T: From<String>>() {}

fn main() {
    requires_from_string::<Instruction>();
}
