/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el } from "./dom.js";
import { icon } from "./icons.js";
import { operatorFacts, operatorPanel } from "./operator-panel.js";
import { integer, object } from "./metadata.js";
import { registerClientAction } from "./registry.js";
import { ClientError } from "./transport.js";

registerClientAction("mail.queue_health", {
  async create({ host, rpc, run }) {
    const { workspace, panel, header } = operatorPanel("Delivery queue", "inbox");
    const worker = el("span", undefined, "operator-state");
    worker.setAttribute("role", "status");
    const summary = el("div");
    header.append(worker);
    let disposed = false;
    const refresh = async () => {
      const data = object(await rpc.call("mail.outgoing", "queue_health", {}), "queue health");
      if (disposed) return;
      const number = (key: string) => integer(data[key], key).toLocaleString();
      if (typeof data["local_runner"] !== "boolean" ||
          (data["latest_error"] !== null && typeof data["latest_error"] !== "string"))
        throw new ClientError("server", "Invalid job queue status.");
      worker.textContent = data["local_runner"] ? "Local worker: Running" : "Local worker: Stopped";
      worker.classList.toggle("trusted", data["local_runner"]);
      const items = [
        ["Waiting", number("waiting")],
        ["Running", number("running")],
        ["Oldest due email", data["oldest_due_seconds"] === null ? "None due" : number("oldest_due_seconds") + " s"],
        ["Latest delivery error", data["latest_error"] ?? "None"],
      ] as const;
      summary.replaceChildren(operatorFacts(items));
    };
    const reload = button("Refresh", () => run(async () => {
      reload.disabled = true;
      try { await refresh(); } finally { reload.disabled = false; }
    }));
    await refresh();
    reload.prepend(icon("refresh-cw"));
    const controls = el("div", undefined, "operator-actions");
    controls.append(reload);
    panel.append(summary, controls);
    host.append(workspace);
    return { dispose() { disposed = true; } };
  },
});
