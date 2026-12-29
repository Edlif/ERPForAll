// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest names every file it ships and the dependencies the crate declares.
#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn the_manifest_lists_every_data_file_and_the_declared_dependencies() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest: toml::Table = include_str!("../manifest.toml").parse().unwrap();
    let list = |key: &str| -> BTreeSet<String> {
        manifest[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().to_owned())
            .collect()
    };
    // a file that is not listed never loads, and nothing says so
    let mut shipped = BTreeSet::new();
    for folder in ["data", "security", "views"] {
        if let Ok(entries) = root.join(folder).read_dir() {
            for entry in entries {
                let name = entry.unwrap().file_name().into_string().unwrap();
                shipped.insert(format!("{folder}/{name}"));
            }
        }
    }
    assert_eq!(list("data"), shipped);
    let declared: BTreeSet<String> = erp_addon_account_exceptions::ADDON
        .depends
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    assert_eq!(list("depends"), declared);
}
