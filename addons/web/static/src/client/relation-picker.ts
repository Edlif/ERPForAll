/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { array, integer, object, text } from "./metadata.js";
import { ClientError, type RpcClient } from "./transport.js";

export interface RelationChoice { readonly id: number; readonly display_name: string }
/** A web_read relation can carry a valid id even when its record has no display name. */
export function readRelationChoice(raw: unknown): RelationChoice {
  const row = object(raw, "relation choice");
  const id = integer(row["id"], "relation id");
  if (id === 0) throw new ClientError("server", "Invalid relation id.");
  const label = row["display_name"];
  return { id, display_name: label == null || label === false || label === "" ? `#${id}` : text(label, "relation name") };
}

export interface RelationSearchOptions {
  readonly rpc: RpcClient; readonly model: string; readonly name: string;
  readonly domain: readonly unknown[]; readonly context: Record<string, unknown>; readonly signal?: AbortSignal;
}
/** The shared name-search protocol, with caller-owned domain/context and bounded dialog results. */
export async function searchRelation(options: RelationSearchOptions): Promise<readonly RelationChoice[]> {
  if (!Array.isArray(options.domain)) throw new ClientError("validation", "Relation domain must be an array.");
  const result = array(await options.rpc.call(options.model, "web_name_search", {
    name: options.name, domain: options.domain, context: options.context,
    specification: { display_name: {} }, limit: 80,
  }, options.signal ? { signal: options.signal } : {}), "relation choices");
  if (result.length > 80) throw new ClientError("server", "Relation search returned more than 80 choices.");
  const seen = new Set<number>();
  return result.map(raw => {
    const { id, display_name } = readRelationChoice(raw);
    if (seen.has(id)) throw new ClientError("server", "Relation search returned duplicate choices.");
    if (new TextEncoder().encode(display_name).length > 8192) throw new ClientError("server", "Relation choice name exceeds 8192 bytes.");
    seen.add(id); return { id, display_name };
  });
}

export function checkedRelationChoice(raw: unknown): RelationChoice {
  const { id, display_name } = readRelationChoice(raw);
  if (new TextEncoder().encode(display_name).length > 8192) throw new ClientError("server", "Saved relation name exceeds 8192 bytes.");
  return { id, display_name };
}
