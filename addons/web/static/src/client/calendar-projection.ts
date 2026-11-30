/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import type { EditorLocale } from "./datetime-values.js";
import type { MessageServices } from "./messages.js";
import { Registry } from "./registry.js";
import type { ServiceController } from "./services.js";
import type { RpcClient } from "./transport.js";

/** A model can project authorized intervals from several sources onto the normal calendar.
 * Projection-local row ids are never used for generic record navigation or CRUD. */
export interface CalendarProjectionEnvironment {
  rpc: RpcClient;
  context: Readonly<Record<string, unknown>>;
  editorLocale: EditorLocale;
  messages: MessageServices;
  userId: number;
  run(job: () => Promise<void>): void;
  reload(): Promise<void>;
  date(): string;
}
export interface CalendarProjection {
  controls: HTMLElement;
  edits?: Pick<ServiceController, "busy" | "dirty" | "discard" | "save">;
  read(request: {
    start: string;
    end: string;
    limit: number;
    domain: unknown[];
  }): Promise<{ records: Record<string, unknown>[] }>;
  canOpen(record: Readonly<Record<string, unknown>>): boolean;
  open(record: Readonly<Record<string, unknown>>): Promise<void>;
  create?(initial: Date): Promise<void>;
  dispose(): void;
}
export type CalendarProjectionFactory = (
  env: CalendarProjectionEnvironment,
) => CalendarProjection;
export const calendarProjections = new Registry<CalendarProjectionFactory>(
  "calendar projection",
);
export function registerCalendarProjection(
  model: string,
  factory: CalendarProjectionFactory,
): void {
  calendarProjections.add(model, factory);
}
