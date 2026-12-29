// SPDX-License-Identifier: MIT OR Apache-2.0
//! The document layout settings of a company, for the report tests: what a document looks like with
//! the settings filled in, and without them.

use erp_fields::Cell;
use erp_orm::{RawVals, Transaction};

pub const HEADER: &str = "Licensed building supplier since 1998";

/// Fill the settings of `company` with the layout style `style`, or clear them all.
pub async fn set(tx: &mut Transaction, company: i64, style: Option<&str>) {
    let value = |value: &str| style.map_or(Cell::Null, |_| Cell::Str(value.into()));
    tx.env()
        .records("res.company")
        .unwrap()
        .browse([company])
        .unwrap()
        .write(
            tx,
            RawVals::new()
                .set_cell("document_style", value(style.unwrap_or_default()))
                .set_cell("document_font", value("serif"))
                .set_cell("document_header", value(HEADER))
                .set_cell("document_color", value("#c0392b")),
        )
        .await
        .unwrap();
}

/// The HTML preview `html` shows the settings with the layout style `style`, or none of them.
#[track_caller]
pub fn check(html: &str, style: Option<&str>) {
    let set = style.is_some();
    for (what, token, expected) in [
        ("the standard accent colour", "color:rgb(8,109,113)", !set),
        ("the brand colour", "color:rgb(192,57,43)", set),
        ("the header text", HEADER, set),
        ("the serif font", "'Noto Serif','Noto Sans'", set),
        (
            "the shaded title",
            "background:rgb(241,243,245)",
            style == Some("shaded"),
        ),
        (
            "the bordered tables",
            "erp-t-bordered\"",
            style == Some("bordered"),
        ),
    ] {
        assert_eq!(html.contains(token), expected, "{what} ({style:?}): {html}");
    }
}
