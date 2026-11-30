// SPDX-License-Identifier: MIT OR Apache-2.0
//! `LabelledData` cannot be converted from a `String`.
use erp_sdk::ai::LabelledData;

fn requires_from_string<T: From<String>>() {}

fn main() {
    requires_from_string::<LabelledData>();
}
