# Vendored crates

Third-party crates carried in this repository as path crates, wired by `[patch.crates-io]` in the workspace
`Cargo.toml`. They are not workspace members: no workspace lints, their own edition. Each keeps its upstream
licence file and `Cargo.toml` licence field. Local modifications are kept as patch files next to the crate or in
the history of the crate's directory.

| Directory | Crate |
|---|---|
| `vendor/citationberg` | `citationberg` with the workspace XML parser |
| `vendor/hyper` | `hyper` |
| `vendor/tokio-postgres` | `tokio-postgres` |
| `vendor/html5ever-bounded` | a bounded-input fork of `html5ever` |

The local `tokio-postgres` client also exposes the major version received during the startup handshake. The ORM uses it to select PostgreSQL 19 or baseline SQL on the current connection without a separate database query.

## citationberg 0.7.0

Source [crates.io archive](https://crates.io/api/v1/crates/citationberg/0.7.0/download),
SHA-256 `756ff1e3d43a9ecc8183932fb4d9fd3971236f3ce4acb62fe51d1cd43297547d`.
The source, README, NOTICE, and MIT and Apache-2.0 licenses are unchanged.
In the published Cargo manifest the quick-xml requirement changes from 0.38.1 to 0.42.
This keeps the report bibliography reader on the same XML parser as imports while
hayagriva still requires citationberg 0.7. Remove the path patch when the upstream
dependency graph accepts the updated parser.
