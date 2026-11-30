/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { registerFieldWidget, resolveFieldWidget, t, type WidgetEnvironment } from "@erpforall/client";

/** Camera and regular upload share the binary control's validation, filename, save and error handling. */
export function receiptWidget(environment: WidgetEnvironment) {
  const field = {
    ...environment.field,
    options: { ...environment.field.options, filename: { model: "hr.expense", name: "receipt_name" } },
  };
  const control = resolveFieldWidget("binary", environment.viewContext ?? "form").render({ ...environment, field });
  const upload = control.node.querySelector<HTMLInputElement>('input[type="file"]');
  if (!upload || !environment.change) return control;

  const camera = document.createElement("input");
  camera.type = "file";
  camera.accept = "image/*";
  camera.setAttribute("capture", "environment");
  camera.hidden = true;
  const trigger = document.createElement("button");
  trigger.type = "button";
  trigger.className = "field-binary-button";
  trigger.textContent = t("Take photo");
  trigger.addEventListener("click", () => camera.click());
  camera.addEventListener("change", () => {
    if (camera.files?.length) {
      upload.files = camera.files;
      upload.dispatchEvent(new Event("change", { bubbles: true }));
      camera.value = "";
    }
  });
  const actions = control.node.querySelector(".field-binary-actions");
  actions?.prepend(trigger);
  control.node.append(camera);
  return control;
}

registerFieldWidget("hr_expense.receipt", { kinds: ["binary"], render: receiptWidget });
