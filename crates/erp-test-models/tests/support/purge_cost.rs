// SPDX-License-Identifier: MIT OR Apache-2.0
//! These harnesses contain no protected external IDs. Uninstall still checks whether the
//! optional protection store exists before release and after data hooks finish.

pub fn data_statements(statements: &[String]) -> usize {
    let schema = statements
        .iter()
        .filter(|s| s.as_str() == "SELECT current_schema()::text")
        .count();
    let relation = statements
        .iter()
        .filter(|s| s.as_str() == "SELECT to_regclass($1::text) IS NOT NULL")
        .count();
    assert_eq!(
        (schema, relation),
        (1, 2),
        "protection store lookups: {statements:#?}"
    );
    statements.len() - schema - relation
}
