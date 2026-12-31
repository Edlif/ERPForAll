/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test, vi } from "vitest";
import { resolveFieldWidget, type WidgetEnvironment } from "@erpforall/client";
import "../src/client.js";

const text = "2 exceptions to review. A line is Rp 100: 10 times the usual Rp 10. The entry is not blocked.";

function notice(extra: Partial<WidgetEnvironment>) {
  return resolveFieldWidget("account_exceptions.notice", "form").render({
    field: { name: "exception_notice", label: "Exceptions to Review", kind: "text", readonly: true },
    viewContext: "form", model: "account.move", value: text, values: { id: 7 }, context: {},
    run: (job: () => Promise<void>) => void job(), ...extra,
  } as unknown as WidgetEnvironment);
}

test("a document tells what waits for a review and leads to all its exceptions", () => {
  const openAction = vi.fn(async () => {});
  const { node, dispose } = notice({ openAction });
  try {
    expect(node.className).toBe("exception-notice");
    expect(node.getAttribute("role")).toBe("status");
    expect(node.querySelector("p")?.textContent).toBe(text);
    const button = node.querySelector("button")!;
    expect(button.textContent).toBe("View details");
    button.click();
    expect(openAction).toHaveBeenCalledExactlyOnceWith({
      xmlId: "account_exceptions.action_exception_all", viewMode: "list", domain: [["move_id", "=", 7]], context: {},
    });
  } finally { dispose(); }
});

test("in a dialog, which leads nowhere, the notice is only its text", () => {
  const { node, dispose } = notice({});
  try {
    expect(node.textContent).toBe(text);
    expect(node.querySelector("button")).toBeNull();
  } finally { dispose(); }
});

test("a document without exceptions to review has no notice", () => {
  const { node, dispose } = notice({ value: false, openAction: async () => {} });
  try { expect(node.childNodes.length).toBe(0); } finally { dispose(); }
});
