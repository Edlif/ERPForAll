//! Non-artifact entries excluded by release preparation's ignore_patterns inventory.
//! Kept dependency-free so the CLI build script and runtime snapshot share selection.

/// These names are packaging/tooling metadata, never lifecycle data inputs.
pub(crate) fn excluded(name: &str) -> bool {
    matches!(
        name,
        "node_modules" | "target" | ".git" | "__pycache__" | ".DS_Store"
    )
}

/// Compile-only frontend source trees (`static/src`, `static/tests`) are bundled into
/// `assets/manifest.json` (which has its own SHA-256 verification) and never participate
/// in database module migrations. Excluding them from per-addon DB lifecycle identity lets
/// CSS/JS/TS/Elang-only releases skip Rust relinking and DB upgrade cascades while every
/// shipped file remains verified in `PACKAGE.json` and `assets/manifest.json`.
pub(crate) fn excluded_relative(relative: &str) -> bool {
    matches!(relative, "static/src" | "static/tests")
        || relative.starts_with("static/src/")
        || relative.starts_with("static/tests/")
}
