/*! SPDX-License-Identifier: MIT OR Apache-2.0 */

export type FlowStep = {
  id: string;
  label: string;
  state: "completed" | "active" | "pending" | "cancelled";
  description?: string;
  metadata?: string;
};

export type FlowSpec = {
  title?: string;
  steps: FlowStep[];
};

export function renderWorkflowFlow(spec: FlowSpec, panel?: HTMLElement): HTMLElement {
  const container = document.createElement("div");
  container.className = "canvas-flow-container";

  const rawSteps = spec.steps;
  const steps: FlowStep[] = Array.isArray(rawSteps)
    ? rawSteps.filter((s): s is FlowStep => Boolean(s && typeof s === "object"))
    : [];
  if (!steps.length) {
    container.textContent = "Tidak ada alur proses yang didefinisikan.";
    return container;
  }

  const timeline = document.createElement("div");
  timeline.className = "canvas-flow-timeline";

  const stepNodes: HTMLElement[] = [];
  const nav = document.createElement("div"); nav.className = "canvas-flow-player";
  const position = document.createElement("span"); position.setAttribute("role", "status");
  const control = (name: string, action: () => void) => {
    const button = document.createElement("button"); button.type = "button"; button.className = "erp-button";
    button.textContent = name; button.onclick = action; return button;
  };
  const progress = document.createElement("div"), fill = document.createElement("span");
  progress.className = "canvas-flow-progress"; progress.setAttribute("aria-hidden", "true"); progress.append(fill);
  let current = 0, playing = false, animation: Animation | undefined;
  const prev = control("Kembali", () => go(current - 1));
  prev.setAttribute("aria-label", "Kembali ke langkah sebelumnya");
  const play = control("Putar", () => {
    if (playing) { pause(); return; }
    if (current === steps.length - 1) go(0);
    playing = true; draw();
    document.addEventListener("visibilitychange", onVisibility);
    if (animation) animation.play(); else animateStep();
  });
  const next = control("Lanjut", () => go(current + 1));
  next.setAttribute("aria-label", "Lanjut ke langkah berikutnya");
  function onVisibility() { if (document.hidden) pause(); }
  function draw() {
    position.textContent = "Langkah " + (current + 1) + " dari " + steps.length;
    play.textContent = playing ? "Jeda" : "Putar";
    prev.disabled = current === 0; next.disabled = current === steps.length - 1;
    stepNodes.forEach((node, i) => {
      if (i === current) node.setAttribute("aria-current", "step"); else node.removeAttribute("aria-current");
    });
  }
  function pause() {
    playing = false; animation?.pause(); document.removeEventListener("visibilitychange", onVisibility); draw();
  }
  function cancel() {
    if (animation) { animation.onfinish = null; animation.cancel(); animation = undefined; }
  }
  function go(index: number) {
    pause(); cancel(); selectStep(Math.min(steps.length - 1, Math.max(0, index)));
  }
  function selectStep(index: number) {
    current = index;
    draw();
    if (timeline.scrollWidth > timeline.clientWidth) {
      const frame = timeline.getBoundingClientRect();
      const step = stepNodes[index]!.getBoundingClientRect();
      if (step.left < frame.left) timeline.scrollLeft += step.left - frame.left;
      else if (step.right > frame.right) timeline.scrollLeft += step.right - frame.right;
    }
  }
  function animateStep() {
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    const frames = reduced ? [{opacity: 1}, {opacity: 1}] : [{transform: "scaleX(0)"}, {transform: "scaleX(1)"}];
    animation = fill.animate(frames, {duration: 2800, fill: "forwards"});
    animation.onfinish = () => {
      cancel();
      if (!playing || !container.isConnected || container.closest("[hidden]") || current === steps.length - 1) { pause(); return; }
      selectStep(current + 1); animateStep();
    };
  }
  // Pausing a hidden or removed panel also releases its document listener.
  panel?.addEventListener("canvas-deactivate", () => { pause(); cancel(); });
  play.hidden = typeof fill.animate !== "function";
  const actions = document.createElement("div");
  actions.className = "canvas-flow-actions";
  actions.setAttribute("role", "group");
  actions.setAttribute("aria-label", "Kontrol alur");
  actions.append(prev, play, next);
  nav.append(position, actions);
  if (steps.length > 1) container.append(nav, progress);
  steps.forEach((step, idx) => {
    const stepEl = document.createElement("div");
    stepEl.className = `canvas-flow-step step-${step.state}`;

    // Node icon / badge
    stepNodes.push(stepEl);
    const nodeBadge = document.createElement("button");
    nodeBadge.type = "button"; nodeBadge.setAttribute("aria-label", "Langkah " + (idx + 1) + " · " + step.label);
    nodeBadge.onclick = () => go(idx);
    nodeBadge.className = `canvas-flow-badge badge-${step.state}`;
    nodeBadge.textContent = String(idx + 1);

    // Step content
    const content = document.createElement("div");
    content.className = "canvas-flow-content";

    const label = document.createElement("h4");
    label.className = "canvas-flow-label";
    label.textContent = step.label;

    const statusBadge = document.createElement("span");
    statusBadge.className = `canvas-status-tag tag-${step.state}`;
    statusBadge.textContent =
      step.state === "completed"
        ? "Selesai"
        : step.state === "active"
        ? "Aktif / Berjalan"
        : step.state === "cancelled"
        ? "Dibatalkan"
        : "Menunggu";

    content.append(label, statusBadge);

    if (step.description) {
      const desc = document.createElement("p");
      desc.className = "canvas-flow-desc";
      desc.textContent = step.description;
      content.append(desc);
    }

    if (step.metadata) {
      const meta = document.createElement("span");
      meta.className = "canvas-flow-meta";
      meta.textContent = step.metadata;
      content.append(meta);
    }

    stepEl.append(nodeBadge, content);
    timeline.append(stepEl);

    // Connector line between steps
    if (idx < steps.length - 1) {
      const connector = document.createElement("div");
      connector.className = `canvas-flow-connector connector-${
        step.state === "completed" ? "completed" : "pending"
      }`;
      timeline.append(connector);
    }
  });

  draw(); container.append(timeline);
  return container;
}
