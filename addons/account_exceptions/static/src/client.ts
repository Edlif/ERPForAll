/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el, registerFieldWidget, t } from "@erpforall/client";

/** What waits for a review on a document, above its title, with the way to all exceptions of the document. */
registerFieldWidget("account_exceptions.notice", {
  kinds: ["text"],
  render(env) {
    const node = el("div", undefined, "exception-notice");
    if (typeof env.value === "string" && env.value) {
      node.setAttribute("role", "status");
      node.append(el("p", env.value));
      const { openAction } = env, document = env.values?.["id"];
      // a dialog and the form of a line lead to no other page
      if (openAction && typeof document === "number") {
        node.append(button(t("View details"), () => env.run(() => openAction({
          xmlId: "account_exceptions.action_exception_all", viewMode: "list",
          domain: [["move_id", "=", document]], context: {},
        })), "erp-button"));
      }
    }
    return { node, dispose() { node.remove(); } };
  },
});
