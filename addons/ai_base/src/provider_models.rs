// SPDX-License-Identifier: MIT OR Apache-2.0
//! Read the account's upstream model IDs without exposing its node-local credential.
use crate::{
    config::Credentials,
    models::{allowed_models, text},
    transport::{Endpoint, bound_client, read_body, status_error},
};
use erp_sdk::prelude::*;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;

/// Source selected in the provider, route or budget editor.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, untagged)]
pub enum CatalogQuery {
    /// Use the persisted provider and return the operator's current allowlist.
    Saved {
        /// Primary key of an accessible provider record.
        provider_id: i64,
    },
    /// Allow discovery before the first Save. The server must already bind the key to this API base.
    Draft {
        /// Name in the protected node configuration.
        name: String,
        /// Selected protocol.
        family: String,
        /// Operator-entered API base.
        base_url: String,
    },
}

/// Metadata read under the Settings user's current permissions. No secret is retained here.
#[derive(PartialEq, Eq)]
pub struct PreparedCatalog {
    name: String,
    family: String,
    base_url: String,
    allowed: BTreeSet<String>,
}

fn catalog_error(detail: &str) -> Error {
    Error::user(format!("erp.ai.model_catalog: {detail}"))
}

impl CatalogQuery {
    /// Check the user and read provider metadata before contacting the vendor.
    ///
    /// # Errors
    /// Refuses non-administrators, malformed drafts and inaccessible provider records.
    pub async fn prepare(&self, tx: &mut Transaction) -> Result<PreparedCatalog> {
        let env = tx.env();
        if !crate::ordinary_user(&env) || !tx.has_group(&env, "base.group_system").await? {
            return Err(Error::access(
                "erp.ai.model_catalog: Settings administrator access is required.",
            ));
        }
        let providers = env.records("ai.provider")?;
        let (name, family, base_url, allowed) = match self {
            Self::Saved { provider_id } if *provider_id > 0 => {
                let row = providers.browse([*provider_id])?;
                (
                    text(row.cell(tx, "name").await?, "ai.provider.name")?,
                    text(row.cell(tx, "family").await?, "ai.provider.family")?,
                    text(row.cell(tx, "base_url").await?, "ai.provider.base_url")?,
                    allowed_models(&row, tx).await?,
                )
            }
            Self::Draft {
                name,
                family,
                base_url,
            } if !name.is_empty()
                && name.len() <= 63
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && matches!(family.as_str(), "anthropic" | "openai_compatible")
                && base_url.len() <= 8192 =>
            {
                // Looking up only the unique identity includes archived and rule-hidden records.
                // An ordinary search could otherwise treat a hidden existing credential name as new.
                let existing = tx
                    .query("SELECT id FROM ai_provider WHERE name=$1", &[name])
                    .await?;
                let denied = || {
                    Error::access(
                        "erp.ai.model_catalog: Save a provider configuration you can edit, then load its models.",
                    )
                };
                if let Some(existing) = existing.first() {
                    let provider = providers.browse([existing.get::<_, i64>(0)])?;
                    if !provider.has_access(tx, erp_sdk::Operation::Read).await?
                        || !provider.has_access(tx, erp_sdk::Operation::Write).await?
                        || text(provider.cell(tx, "name").await?, "ai.provider.name")? != *name
                        || text(provider.cell(tx, "family").await?, "ai.provider.family")?
                            != *family
                        || text(provider.cell(tx, "base_url").await?, "ai.provider.base_url")?
                            != *base_url
                    {
                        return Err(denied());
                    }
                } else if !providers.has_access(tx, erp_sdk::Operation::Create).await? {
                    return Err(denied());
                }
                (
                    name.clone(),
                    family.clone(),
                    base_url.clone(),
                    BTreeSet::new(),
                )
            }
            _ => {
                return Err(Error::validation(
                    "erp.ai.model_catalog: Select a valid provider.",
                ));
            }
        };
        Ok(PreparedCatalog {
            name,
            family,
            base_url,
            allowed,
        })
    }
}

#[derive(Deserialize)]
struct Page {
    data: Vec<Id>,
    has_more: Option<bool>,
    last_id: Option<String>,
}
#[derive(Deserialize)]
struct Id {
    id: String,
}

impl PreparedCatalog {
    /// Fetch the complete sorted model list, bounded by the configured deadline and response size.
    ///
    /// # Errors
    /// Returns a sanitized error for an unbound credential, upstream failure or malformed catalog.
    pub async fn fetch(&self, credentials: &Credentials) -> Result<Json> {
        let (client, endpoint) = bound_client(credentials, &self.name, &self.family, &self.base_url, Endpoint::Models)
            .map_err(|_| catalog_error("Check the provider protocol and its server-side credential and API endpoint binding."))?;
        let anthropic = self.family == "anthropic";
        tokio::time::timeout(credentials.timeout, async {
            let mut remaining = credentials.response_bytes;
            let mut models = BTreeSet::new();
            let mut cursor: Option<String> = None;
            // A vendor returning tiny pages must not cause an unbounded sequence of outbound calls.
            for _ in 0..32 {
                let mut page_url = endpoint.clone();
                if anthropic {
                    let mut params = page_url.query_pairs_mut();
                    params.append_pair("limit", "100");
                    if let Some(id) = &cursor {
                        params.append_pair("after_id", id);
                    }
                }
                let reply = client
                    .get(page_url)
                    .send()
                    .await
                    .map_err(|_| catalog_error("The provider could not be reached."))?;
                if !reply.status().is_success() {
                    let error = status_error(&self.name, reply.status());
                    return Err(catalog_error(&error.to_string()));
                }
                let bytes = read_body(&self.name, remaining, reply).await.map_err(|_| {
                    catalog_error(
                        "The model list is incomplete or exceeds the configured response limit.",
                    )
                })?;
                remaining -= bytes.len();
                let page: Page = serde_json::from_slice(&bytes)
                    .map_err(|_| catalog_error("The provider returned an invalid model list."))?;
                let last = page.data.last().map(|entry| entry.id.as_str());
                let more = match (anthropic, page.has_more) {
                    (true, Some(more)) => more,
                    (false, None | Some(false)) => false,
                    _ => {
                        return Err(catalog_error(
                            "The provider returned unsupported model pagination.",
                        ));
                    }
                };
                if more && (last.is_none() || page.last_id.as_deref() != last) {
                    return Err(catalog_error(
                        "The provider returned an invalid model cursor.",
                    ));
                }
                for entry in page.data {
                    if !super::models::valid_model_id(&entry.id) || !models.insert(entry.id) {
                        return Err(catalog_error(
                            "The provider returned a duplicate or invalid model identifier.",
                        ));
                    }
                }
                if !more {
                    return Ok(json!({"models":models, "allowed_models":self.allowed}));
                }
                cursor = page.last_id;
            }
            Err(catalog_error(
                "The model list exceeded the pagination limit.",
            ))
        })
        .await
        .map_err(|_| catalog_error("The provider timed out while listing models."))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_source_cannot_override_its_endpoint_or_supply_a_credential() {
        for mixed in [
            json!({"provider_id":4, "base_url":"https://example.invalid/v1"}),
            json!({"provider_id":4, "name":"other"}),
            json!({"name":"local","family":"anthropic","base_url":"https://example.invalid/v1","token":"unsaved"}),
        ] {
            assert!(serde_json::from_value::<CatalogQuery>(mixed).is_err());
        }
    }
}
