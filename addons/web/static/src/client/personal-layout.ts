/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import type { PersonalCard } from "./personal-data.js";

export const span = (value: number): number => Math.min(12, Math.max(1, value));

/** A gesture previews a grid placement. Only pointerup changes the layout draft. */
export function layoutGesture(
  grid: HTMLElement, tile: HTMLElement, start: PointerEvent, card: PersonalCard,
  resize: boolean, move: (index: number) => void, finish: () => void,
): () => void {
  const handle = start.currentTarget as HTMLElement, pointer = start.pointerId;
  const css = getComputedStyle(grid), bounds = grid.getBoundingClientRect();
  const column = (bounds.width + parseFloat(css.columnGap)) / 12;
  const row = parseFloat(css.gridAutoRows) + parseFloat(css.rowGap);
  const stacked = css.gridTemplateColumns.split(" ").length === 1;
  const direction = css.direction === "rtl" ? -1 : 1;
  let target: HTMLElement | null = null, width = card.width, height = card.height;
  const events = new AbortController(), options = { signal: events.signal };
  const hint = document.createElement("span");
  hint.className = "personal-drag-hint";
  hint.setAttribute("aria-hidden", "true");
  let frame = 0;
  const preview = (event: PointerEvent): void => {
    if (event.pointerId !== pointer) return;
    const dx = event.clientX - start.clientX;
    const dy = event.clientY - start.clientY + bounds.top - grid.getBoundingClientRect().top;
    if (resize) {
      if (!stacked && column > 0) width = span(card.width + Math.round(direction * dx / column));
      if (row > 0) height = span(card.height + Math.round(dy / row));
      tile.style.setProperty("--card-width", String(width));
      tile.style.setProperty("--card-height", String(height));
      hint.textContent = stacked ? "↕ " + height : width + " × " + height;
    } else {
      const over = document.elementFromPoint(event.clientX, event.clientY)?.closest<HTMLElement>(".personal-card");
      target?.classList.remove("personal-drop");
      target = over && over !== tile && over.parentElement === grid ? over : null;
      target?.classList.add("personal-drop");
      hint.textContent = card.title;
    }
    hint.style.left = Math.max(4, Math.min(event.clientX + 12, window.innerWidth - hint.offsetWidth - 6)) + "px";
    hint.style.top = Math.max(4, event.clientY - 40) + "px";
  };
  const end = (event?: PointerEvent): void => {
    if (event && event.pointerId !== pointer) return;
    const commit = event?.type === "pointerup";
    if (commit) preview(event);
    cancelAnimationFrame(frame);
    events.abort();
    if (handle.hasPointerCapture(pointer)) handle.releasePointerCapture(pointer);
    tile.classList.remove("personal-dragging");
    target?.classList.remove("personal-drop");
    hint.remove();
    finish();
    if (resize) {
      if (commit) { card.width = width; card.height = height; }
      tile.style.setProperty("--card-width", String(card.width));
      tile.style.setProperty("--card-height", String(card.height));
    } else if (commit && target) move(Array.from(grid.children).indexOf(target));
  };
  handle.setPointerCapture(pointer);
  tile.classList.add("personal-dragging");
  document.body.append(hint);
  preview(start);
  // Pointer capture suppresses native scrolling. Follow the board, never an embedded report.
  let scroll = grid.parentElement;
  while (scroll && !/auto|scroll/.test(getComputedStyle(scroll).overflowY)) scroll = scroll.parentElement;
  const viewport = scroll ?? document.scrollingElement;
  const follow = (event: PointerEvent): void => {
    if (event.pointerId !== pointer) return;
    cancelAnimationFrame(frame);
    preview(event);
    if (!viewport) return;
    const rect = scroll?.getBoundingClientRect();
    const edge = event.clientY - (rect?.top ?? 0) < 36 ? -1 : (rect?.bottom ?? innerHeight) - event.clientY < 36 ? 1 : 0;
    if (edge === 0) return;
    const tick = (): void => {
      const old = viewport.scrollTop;
      viewport.scrollTop += edge * 12;
      if (old === viewport.scrollTop) return;
      preview(event);
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
  };
  handle.addEventListener("pointermove", follow, options);
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"] as const) {
    handle.addEventListener(type, end, options);
  }
  window.addEventListener("blur", () => end(), options);
  document.addEventListener("keydown", e => {
    if (e.key === "Escape") { e.preventDefault(); end(); }
  }, options);
  return () => end();
}
