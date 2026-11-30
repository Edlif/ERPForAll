/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { registerFieldWidget, t } from "@erpforall/client";

registerFieldWidget("hr_leave.clock", {
  kinds: ["integer"],
  render(env) {
    const value = typeof env.value === "number" ? env.value : 0;
    const hh = Math.floor(value / 60),
      mm = value % 60;
    const two = (n: number) => String(n).padStart(2, "0");
    const root = document.createElement("span");
    if (env.field.readonly || env.viewContext === "list") {
      root.textContent = two(hh) + ":" + two(mm);
    } else {
      const hour = document.createElement("select"),
        minute = document.createElement("select");
      for (let h = 0; h <= (env.field.name === "end_minute" ? 24 : 23); h++)
        hour.add(new Option(two(h), String(h)));
      for (let m = 0; m < 60; m++) minute.add(new Option(two(m), String(m)));
      hour.value = String(hh);
      minute.value = String(mm);
      minute.disabled = hh === 24;
      hour.setAttribute("aria-label", env.field.label + " · " + t("hours"));
      minute.setAttribute("aria-label", env.field.label + " · " + t("minutes"));
      function update() {
        if (hour.value === "24") minute.value = "0";
        minute.disabled = hour.value === "24";
        env.change(Number(hour.value) * 60 + Number(minute.value));
      }
      hour.onchange = update;
      minute.onchange = update;
      root.append(hour, document.createTextNode(" : "), minute);
    }
    return {
      node: root,
      dispose() {
        root.remove();
      },
    };
  },
});

registerFieldWidget("hr_leave.weekday", {
  kinds: ["integer"],
  render(env) {
    const locale = env.editorLocale?.lang.replaceAll("_", "-") || "en";
    const fmt = new Intl.DateTimeFormat(locale, {
      weekday: "long",
      timeZone: "UTC",
    });
    const days = Array.from({ length: 7 }, (_, i) =>
      fmt.format(Date.UTC(2024, 0, i + 1)),
    );
    const node = document.createElement("select");
    node.setAttribute("aria-label", env.field.label);
    node.add(new Option(t("Select a weekday"), "0"));
    days.forEach((label, i) => node.add(new Option(label, String(i + 1))));
    node.value = String(env.value || 0);
    node.disabled = env.field.readonly || env.viewContext === "list";
    node.onchange = () => env.change(Number(node.value));
    return {
      node,
      dispose() {
        node.remove();
      },
    };
  },
});
