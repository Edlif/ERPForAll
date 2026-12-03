// SPDX-License-Identifier: MIT OR Apache-2.0
//! Follower visibility composes with the model's existing grants and company boundary.
use erp_sdk::access::{AccessCtx, AccessSuper, Operation, PrincipalParam, UserPath};
use erp_sdk::domain::Value as D;
use erp_sdk::prelude::*;

use crate::{ProjectProject, ProjectTask};

/// A follower belongs to its thread's model and id. Match the partner on that same row.
fn following(ctx: &AccessCtx, model: &str) -> Result<Domain> {
    let partner = ctx.param(PrincipalParam::UserPath(UserPath::parse("partner_id")?));
    let follower = Domain::condition("res_model", Operator::Eq, model)?
        & Domain::condition("partner_id", Operator::Eq, partner)?;
    Ok(Domain::condition(
        "message_follower_ids",
        Operator::AnyBypass,
        D::Domain(follower),
    )?)
}

struct ProjectVisibility;
#[methods(ProjectProject, addon = "project")]
impl ProjectVisibility {
    #[access_domain]
    fn _access_domain(ctx: &AccessCtx, op: Operation, sup: AccessSuper) -> Result<Domain> {
        let base = sup.call(ctx, op)?;
        if ctx.has_group("project.group_project_manager")? {
            return Ok(base);
        }
        let mut visible = Domain::condition("privacy_visibility", Operator::Eq, "company")?;
        if ctx.has_group("base.group_user")? {
            visible = visible | following(ctx, "project.project")?;
        }
        Ok(base & visible)
    }
}

struct TaskVisibility;
#[methods(ProjectTask, addon = "project")]
impl TaskVisibility {
    #[access_domain]
    fn _access_domain(ctx: &AccessCtx, op: Operation, sup: AccessSuper) -> Result<Domain> {
        let base = sup.call(ctx, op)?;
        let unrestricted = Domain::condition("project_id", Operator::Eq, false)?
            | Domain::condition("project_id.privacy_visibility", Operator::Eq, "company")?;
        let mut visible = unrestricted | Domain::condition("project_id", Operator::Access, "read")?;
        // A task invitation allows reading the assigned work without exposing the project.
        // Creating or moving work into a restricted project requires visibility on its parent.
        if op == Operation::Read && ctx.has_group("base.group_user")? {
            visible = visible
                | following(ctx, "project.task")?
                | Domain::condition("user_ids", Operator::Eq, ctx.param(PrincipalParam::Uid))?;
        }
        Ok(base & visible)
    }
}
