// SPDX-License-Identifier: MIT OR Apache-2.0
import { describe, expect, it } from "vitest";
import { returnItems } from "../src/receipt.js";
import type { PosOrderLineRecord } from "../src/api.js";
import { applyCatalogDelta, defaultSelection, displayLines, quoteOffline } from "../src/offline-pricing.js";
import { decodeCatalogResponse, encodeCartPayload, type BundleSelection } from "../src/wire.js";
import { JAKARTA_CATALOG_FIXTURE, OFFICE_BUNDLE_FIXTURE as kit } from "./fixtures.js";

function catalog(product = kit) {
  return applyCatalogDelta(
    null,
    decodeCatalogResponse({
      ...JAKARTA_CATALOG_FIXTURE,
      version: 2,
      products: [product],
      promotion: { rules: [] },
    }),
  );
}
const defaults = defaultSelection(kit)!;
function cart(choices: BundleSelection = defaults) {
  return { key: "sale", lines: [{ key: "a", product_id: 60, qty: "2", bundle: choices }], payments: [] };
}

describe("retail bundles", () => {
  it("uses frozen component prices and taxes, while displaying one commercial item", () => {
    const offline = quoteOffline(catalog(), cart());
    expect(offline.offlineEligible).toBe(true);
    expect(offline.quote.lines.map(l => [l.product_id, l.qty, l.net, l.tax])).toEqual([
      [51, "2", "300", "30"],
      [50, "4", "300", "0"],
    ]);
    expect(offline.quote.total).toBe("630");
    expect(displayLines(offline.quote.lines).map(l => [l.name, l.qty, l.total])).toEqual([
      ["Paket Kantor", "2", "630"],
    ]);
  });
  it("shows all packed units on the printed parent, and counts loose items against bundle stock", () => {
    const product = structuredClone(kit);
    const mouse = product.bundle!.slots[1]!.options[0]!.item;
    Object.assign(mouse, { storable: true, bundle_free_qty: "4" });
    const stock = applyCatalogDelta(
      null,
      decodeCatalogResponse({
        ...JAKARTA_CATALOG_FIXTURE,
        version: 2,
        products: [product, mouse],
        promotion: { rules: [] },
      }),
    );
    const order = cart();
    const full = quoteOffline(stock, order);
    expect(full.offlineEligible).toBe(true);
    expect(displayLines(full.quote.lines)[0]!.bundle_group!.contents[1]!.qty).toBe("4");
    const more = quoteOffline(stock, {
      ...order,
      lines: [...order.lines, { key: "extra", product_id: mouse.product_id, qty: "1" }],
    });
    expect(more.offlineEligible).toBe(false);
    expect(more.blockers.join(" ")).toMatch(/Insufficient stock/);
  });
  it("keeps an unconfigured catalog entry visible and refuses it before cash acceptance", () => {
    const broken = { ...kit, bundle_unavailable: "Configure bundle slots." };
    const snapshot = catalog(broken);
    expect(snapshot.products).toHaveLength(1);
    expect(() => quoteOffline(snapshot, cart())).toThrow("Configure bundle slots.");
  });
  it("offers one whole-set return input with the original IDs and separate inputs for component returns", () => {
    const whole = { ...kit, bundle: { ...kit.bundle!, returns: "whole" as const } };
    const lines = quoteOffline(catalog(whole), cart()).quote.lines;
    const physical: PosOrderLineRecord[] = lines.map((line, i) => ({
      id: 30 + i,
      key: line.key,
      name: line.name,
      product_id: [line.product_id, line.name],
      is_gift: false,
      qty: line.qty,
      returned_qty: "0",
      total: line.total,
      unit_price: line.unit_price,
    }));
    const groups = returnItems(physical, lines);
    expect(groups.map(g => [g.name, g.remaining.toString()])).toEqual([["Paket Kantor", "2"]]);
    expect(groups[0]!.lines.map(l => [l.id, l.units.toString()])).toEqual([
      [30, "1"],
      [31, "2"],
    ]);
    const parts = returnItems(physical, quoteOffline(catalog(), cart()).quote.lines);
    expect(parts.map(p => [p.name, p.remaining.toString()])).toEqual([
      ["Paket Kantor — Keyboard", "2"],
      ["Paket Kantor — Mouse", "4"],
    ]);
  });
  it("identifies each selection in a queued sale and applies a per-unit surcharge", () => {
    const alternate = {
      version: 1 as const,
      slots: [
        { slot_id: 11, product_id: 51 },
        { slot_id: 12, product_id: 52 },
      ],
    };
    expect(JSON.parse(encodeCartPayload(cart(alternate))).lines[0].bundle).toEqual(alternate);
    const priced = quoteOffline(catalog(), cart(alternate)).quote;
    expect(priced.total).toBe("651");
    expect(priced.lines[1]!.product_id).toBe(52);
    expect(() =>
      quoteOffline(catalog(), cart({ version: 1, slots: [{ slot_id: 11, product_id: 52 }] })),
    ).toThrow();
  });
  it("keeps stocked kits on their parent SKU and refuses tracked components in pick mode", () => {
    const stocked = {
      ...kit,
      bundle: {
        ...kit.bundle!,
        mode: "stock" as const,
        returns: "whole" as const,
        slots: kit.bundle!.slots.map(slot => ({ ...slot, options: slot.options.slice(0, 1) })),
      },
    };
    expect(quoteOffline(catalog(stocked), cart()).quote.lines.map(l => l.product_id)).toEqual([60]);
    const tracked = structuredClone(kit);
    const part = tracked.bundle!.slots[0]!.options[0]!.item;
    Object.assign(part, { tracking_required: true });
    expect(() => quoteOffline(catalog(tracked), cart())).toThrow(/lot or serial/);
  });
});
