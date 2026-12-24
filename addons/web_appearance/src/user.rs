// SPDX-License-Identifier: MIT OR Apache-2.0
//! The user's own theme and background, chosen in My Preferences, and the method the web client asks for both levels.

use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;

use crate::company;

/// The user follows the company's background.
const FOLLOW_COMPANY: &str = "company";

/// The appearance choices of `res.users`.
#[extend(ResUsers, addon = "web_appearance")]
pub struct UserAppearance {
    /// The theme the user wants: `default` or the id of an installed theme; empty follows the company.
    /// `user_writeable`: a display choice that affects only the user's own screen, like `color_scheme`.
    #[field(
        char,
        size = 64,
        string = "Appearance",
        help = "The theme of your own pages. Empty: the theme of the company you work in.",
        user_writeable
    )]
    pub appearance_theme: Option<Arc<str>>,
    /// The background the user wants behind the pages: a background of the web client, or the company's.
    #[field(
        selection,
        selection = [
            ("company", "Company background"),
            ("none", "Clean Canvas"),
            ("liquid-teal", "Liquid Teal"),
            ("tahoe-ribbon", "Tahoe Ribbon"),
            ("alpine-horizon", "Alpine Horizon"),
            ("architectural-silk", "Architectural Silk"),
            ("midnight-aurora", "Midnight Aurora")
        ],
        default = "company",
        string = "Background",
        help = "The background of your own pages.",
        user_writeable
    )]
    pub appearance_wallpaper: Option<Arc<str>>,
}

#[methods(ResUsers, addon = "web_appearance")]
impl UserAppearance {
    /// A chosen theme is one this database can show.
    #[constrains("appearance_theme")]
    async fn _check_appearance_theme(
        this: &RecordSet<ResUsers>,
        tx: &mut Transaction,
    ) -> Result<()> {
        let rows = this.as_records().read(tx, &["appearance_theme"]).await?;
        for row in &rows {
            if let Some(Value::Str(id)) = row.get("appearance_theme")
                && !id.is_empty()
                && !company::theme_installed(this.env(), id)
            {
                return Err(company::not_installed(id));
            }
        }
        Ok(())
    }

    /// The caller's own choices and those of the company the page works in. The client applies the narrowest one:
    /// `user`, then `company`, then the theme of the database.
    ///
    /// # Errors
    ///
    /// `Access` for a portal or public user; settings and database read failures.
    #[method]
    #[rpc(effect = read, model)]
    async fn erp_appearance(this: &RecordSet<ResUsers>, tx: &mut Transaction) -> Result<Value> {
        if !this.env().su() && !tx.has_group(this.env(), "base.group_user").await? {
            return Err(Error::access(
                "Themes and backgrounds are available only to internal users.",
            ));
        }
        let own = this
            .as_records()
            .env()
            .records("res.users")?
            .browse(vec![this.env().uid()])?
            .sudo(true);
        let rows = own
            .read(tx, &["appearance_theme", "appearance_wallpaper"])
            .await?;
        let row = rows
            .first()
            .ok_or_else(|| Error::invariant("the signed-in user has no record"))?;
        let text = |field: &str, empty: &str| match row.get(field) {
            Some(Value::Str(value)) if !value.is_empty() => value.to_string(),
            _ => empty.to_owned(),
        };
        let (company_theme, company_wallpaper) = match this.env().company_id()? {
            Some(id) => company::appearance(tx, id).await?,
            None => (
                company::FOLLOW_DATABASE.to_owned(),
                company::MATCH_THEME.to_owned(),
            ),
        };
        Ok(Value::Json(Arc::new(json!({
            "wire_major": 1,
            "user": {
                "theme": text("appearance_theme", ""),
                "wallpaper": text("appearance_wallpaper", FOLLOW_COMPANY),
            },
            "company": { "theme": company_theme, "wallpaper": company_wallpaper },
        }))))
    }
}
