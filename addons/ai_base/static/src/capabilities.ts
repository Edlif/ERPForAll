/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { ClientError, registerClientActionRedirect, t, type ClientActionRedirectEnvironment, type Route } from "@erpforall/client";

/** Existing bookmarks keep their menu and companies when opening the native catalog. */
export async function catalogBookmark(
  { rpc, route, context, signal }: ClientActionRedirectEnvironment,
  kind: "tool" | "skill",
): Promise<Route> {
  const value = await rpc.call("ir.actions.act_window", "erp_load_web_action_ref", {
    xml_id: `ai_base.${kind}_catalog_action`, context,
  }, { signal });
  const action = value as { id?: unknown; wire_major?: unknown; target?: unknown; model?: unknown } | null;
  if (action?.wire_major !== 1 || action.target !== "current" || action.model !== "ai.capability" ||
      typeof action.id !== "number" || !Number.isSafeInteger(action.id) || action.id < 1) {
    throw new ClientError("server", t("The Assistant catalog action is invalid."));
  }
  return { action: String(action.id), menu: route.menu, cids: route.cids, debug: route.debug };
}

registerClientActionRedirect("ai_base.tools", env => catalogBookmark(env, "tool"));
registerClientActionRedirect("ai_base.skills", env => catalogBookmark(env, "skill"));
