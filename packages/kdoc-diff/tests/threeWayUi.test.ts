import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Window } from "happy-dom";
import {
  createDiffViewerController,
  kdocDiffUiLabels,
  type JSONContent,
  type KdocThreeWayMergeDecisions,
} from "../dist/core/index.js";
import { KdocDiffView } from "../dist/index.js";
import { mountKdocDiff } from "../dist/vanilla/index.js";

let win: Window;

before(() => {
  win = new Window({ url: "http://localhost:5173/", width: 1280, height: 900 });
  if (typeof win.ResizeObserver === "undefined") {
    class MockResizeObserver {
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    (win as unknown as { ResizeObserver: unknown }).ResizeObserver =
      MockResizeObserver;
  }
  if (!win.HTMLElement.prototype.scrollIntoView) {
    win.HTMLElement.prototype.scrollIntoView = () => {};
  }
  for (const key of [
    "window",
    "document",
    "navigator",
    "customElements",
    "CustomEvent",
    "HTMLElement",
    "Element",
    "Node",
    "ShadowRoot",
    "DocumentFragment",
    "Event",
    "MouseEvent",
    "KeyboardEvent",
    "MutationObserver",
    "ResizeObserver",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "getComputedStyle",
  ] as const) {
    const val =
      key === "window" ? win : (win as unknown as Record<string, unknown>)[key];
    if (val !== undefined) {
      Object.defineProperty(globalThis, key, {
        configurable: true,
        writable: true,
        value:
          typeof val === "function" && !/^[A-Z]/.test(key)
            ? val.bind(win)
            : val,
      });
    }
  }
});

after(() => {
  win.document.body.innerHTML = "";
});

const p = (id: string, text: string): JSONContent => ({
  type: "paragraph",
  attrs: { id },
  content: [{ type: "text", text }],
});

test("kdocDiffUiLabels provides zh/en three-way merge labels", () => {
  const zh = kdocDiffUiLabels("zh");
  const en = kdocDiffUiLabels("en");
  assert.match(zh.threeWaySummary(2, 1), /已自动合并 2 处.*待解决 1 处冲突/);
  assert.match(en.threeWaySummary(2, 1), /2 auto-merged, 1 conflict remaining/);
  assert.equal(zh.threeWayConflictsOnly, "仅看冲突");
  assert.equal(en.threeWayConflictsOnly, "Conflicts only");
  assert.equal(zh.threeWayPickCurrent, "采用当前版本");
  assert.equal(zh.threeWayPickIncoming, "采用传入版本");
  assert.equal(zh.threeWayPickBase, "保留基线");
  assert.equal(zh.threeWayStatusConverged, "已收敛");
  assert.equal(zh.threeWayReadonlyBadge, "只读锁定");
});

test("controller manages three-way state, conflict filter, conflict stepper, bulk decisions, and readonly guards", () => {
  const base = {
    label: "Base",
    blocks: [
      p("same", "Same"),
      p("auto_cur", "Base auto"),
      p("conv", "Conv base"),
      p("conf_1", "Conf 1 base"),
      p("conf_ro", "RO base"),
    ],
  };
  const left = {
    label: "Current",
    blocks: [
      p("same", "Same"),
      p("auto_cur", "Cur auto"),
      p("conv", "Conv same"),
      p("conf_1", "Conf 1 cur"),
      p("conf_ro", "RO cur"),
    ],
  };
  const right = {
    label: "Incoming",
    blocks: [
      p("same", "Same"),
      p("auto_cur", "Base auto"),
      p("conv", "Conv same"),
      p("conf_1", "Conf 1 inc"),
      p("conf_ro", "RO tampered"),
    ],
  };

  const events: Array<{
    decisions: KdocThreeWayMergeDecisions;
    anchorId: string;
    choice: string;
  }> = [];

  const ctrl = createDiffViewerController({
    base,
    left,
    right,
    readonlyBlockIds: ["conf_ro"],
    collapseUnchanged: false,
    onThreeWayDecisionChange: (decisions, change) => {
      events.push({
        decisions,
        anchorId: change.anchorId,
        choice: change.choice,
      });
    },
  });

  try {
    const snap0 = ctrl.getSnapshot();
    assert.equal(snap0.isThreeWay, true);
    assert.ok(snap0.threeWayDiff);
    assert.equal(snap0.threeWayStats.autoMerged, 2); // auto_cur + conv
    assert.equal(snap0.threeWayStats.totalConflicts, 2);
    assert.equal(snap0.threeWayStats.unresolvedConflicts, 2);
    assert.equal(snap0.threeWayStats.resolvedConflicts, 0);
    assert.equal(snap0.threeWayStats.readonlyViolations, 1);
    assert.equal(snap0.showConflictsOnly, false);
    assert.equal(snap0.activeConflictIndex, -1);

    const [conf1Anchor, confRoAnchor] = snap0.threeWayDiff.conflictAnchorIds;
    assert.ok(conf1Anchor && confRoAnchor);

    // Step forward/backward across conflicts
    ctrl.stepConflict(1);
    assert.equal(ctrl.getSnapshot().activeConflictIndex, 0);
    assert.equal(ctrl.getSnapshot().focusedAnchorId, conf1Anchor);
    ctrl.stepConflict(1);
    assert.equal(ctrl.getSnapshot().activeConflictIndex, 1);
    assert.equal(ctrl.getSnapshot().focusedAnchorId, confRoAnchor);
    ctrl.stepConflict(-1);
    assert.equal(ctrl.getSnapshot().activeConflictIndex, 0);

    // Toggle conflicts-only filter
    ctrl.toggleConflictsOnly();
    const filtered = ctrl.getSnapshot();
    assert.equal(filtered.showConflictsOnly, true);
    assert.equal(filtered.visibleBlocks.length, 2);

    // Readonly guard refuses "incoming" on conf_ro
    const blockedChange = ctrl.setThreeWayDecision(confRoAnchor, "incoming");
    assert.equal(blockedChange.kind, "none");
    assert.equal(ctrl.getSnapshot().threeWayDecisions[confRoAnchor], undefined);

    // Single decision allowed on conf_1 ("incoming") and conf_ro ("base")
    ctrl.setThreeWayDecision(conf1Anchor, "incoming");
    ctrl.setThreeWayDecision(confRoAnchor, "base");
    const snapDecided = ctrl.getSnapshot();
    assert.equal(snapDecided.threeWayStats.resolvedConflicts, 2);
    assert.equal(snapDecided.threeWayStats.unresolvedConflicts, 0);
    assert.equal(snapDecided.threeWayDecisions[conf1Anchor], "incoming");
    assert.equal(snapDecided.threeWayDecisions[confRoAnchor], "base");
    assert.equal(events.length, 2);

    // Bulk incoming skips readonly locked block
    ctrl.setAllThreeWayConflictDecisions("incoming");
    const snapBulk = ctrl.getSnapshot();
    assert.equal(snapBulk.threeWayDecisions[conf1Anchor], "incoming");
    assert.equal(snapBulk.threeWayDecisions[confRoAnchor], "base");
  } finally {
    ctrl.destroy();
  }
});

test("KdocDiffView (React SSR), mountKdocDiff (Vanilla), and <kdoc-diff> (Web Component) expose three-way summary, conflict filter, stepper, decisions, and readonly disabled state", async () => {
  const base = {
    label: "Base",
    blocks: [
      p("same", "Unchanged"),
      p("auto", "Base auto"),
      p("conv", "Base conv"),
      p("conf", "Base conf"),
      p("ro", "Base ro"),
    ],
  };
  const left = {
    label: "Current",
    blocks: [
      p("same", "Unchanged"),
      p("auto", "Current auto"),
      p("conv", "Same conv"),
      p("conf", "Current conf"),
      p("ro", "Base ro"),
    ],
  };
  const right = {
    label: "Incoming",
    blocks: [
      p("same", "Unchanged"),
      p("auto", "Base auto"),
      p("conv", "Same conv"),
      p("conf", "Incoming conf"),
      p("ro", "Tampered ro"),
    ],
  };

  // 1) React SSR unified & split views
  const html = renderToStaticMarkup(
    React.createElement(KdocDiffView, {
      base,
      left,
      right,
      readonlyBlockIds: ["ro"],
      collapseUnchanged: false,
    }),
  );
  assert.match(html, /data-diff-three-way-bar/);
  assert.match(html, /已自动合并 2 处，待解决 1 处冲突/);
  assert.match(html, /data-diff-three-way-badge="converged"/);
  assert.match(html, /已收敛/);
  assert.match(html, /1 处只读拦截/);
  assert.match(html, /仅看冲突/);
  assert.match(html, /采用当前版本/);
  assert.match(html, /采用传入版本/);
  assert.match(html, /保留基线/);
  assert.match(html, /只读锁定/);
  assert.match(
    html,
    /<button[^>]*disabled=""[^>]*data-diff-three-way-anchor="blk-ro"[^>]*data-diff-three-way-pick="incoming"|<button[^>]*data-diff-three-way-anchor="blk-ro"[^>]*data-diff-three-way-pick="incoming"[^>]*disabled/,
  );

  const splitHtml = renderToStaticMarkup(
    React.createElement(KdocDiffView, {
      base,
      left,
      right,
      defaultViewMode: "split",
      readonlyBlockIds: ["ro"],
      collapseUnchanged: false,
    }),
  );
  assert.match(splitHtml, /data-diff-three-way-choice-bar/);

  // 2) Vanilla interactive DOM
  const host = win.document.createElement("div");
  win.document.body.appendChild(host);
  const events: Array<{
    decisions: KdocThreeWayMergeDecisions;
    choice: string;
  }> = [];
  const handle = mountKdocDiff(host, {
    base,
    left,
    right,
    readonlyBlockIds: ["ro"],
    collapseUnchanged: false,
    onThreeWayDecisionChange: (decisions, change) => {
      events.push({ decisions, choice: change.choice });
    },
  });
  try {
    assert.match(
      host.querySelector("[data-diff-three-way-summary]")?.textContent ?? "",
      /已自动合并 2 处，待解决 1 处冲突/,
    );

    // Filter conflicts only
    const filterBtn = host.querySelector<HTMLButtonElement>(
      "[data-diff-conflicts-only]",
    );
    assert.ok(filterBtn);
    filterBtn.click();
    assert.equal(
      host.querySelectorAll("[data-diff-anchor]").length,
      1,
      "conflicts-only filter should render only the conflict block",
    );

    // Step to conflict
    const nextBtn = host.querySelector<HTMLButtonElement>(
      '[data-diff-conflict-step="next"]',
    );
    assert.ok(nextBtn);
    nextBtn.click();
    assert.equal(
      host.querySelector("[data-diff-conflict-counter]")?.textContent?.trim(),
      "1 / 1",
    );

    // Pick "incoming" on conflict block
    const pickInc = host.querySelector<HTMLButtonElement>(
      '[data-diff-three-way-anchor="blk-conf"][data-diff-three-way-pick="incoming"]',
    );
    assert.ok(pickInc);
    pickInc.click();
    assert.equal(events.length, 1);
    assert.equal(events[0]?.choice, "incoming");
    assert.match(
      host.querySelector("[data-diff-three-way-summary]")?.textContent ?? "",
      /已自动合并 2 处，待解决 0 处冲突/,
    );

    // Bulk base
    const allBaseBtn = host.querySelector<HTMLButtonElement>(
      '[data-diff-three-way-all="base"]',
    );
    assert.ok(allBaseBtn);
    allBaseBtn.click();
    assert.equal(handle.getThreeWayDecisions()["blk-conf"], "base");

    // Disable filter to inspect readonly locked block
    host
      .querySelector<HTMLButtonElement>("[data-diff-conflicts-only]")
      ?.click();
    const roIncBtn = host.querySelector<HTMLButtonElement>(
      '[data-diff-three-way-anchor="blk-ro"][data-diff-three-way-pick="incoming"]',
    );
    assert.ok(roIncBtn);
    assert.equal(roIncBtn.disabled, true);
  } finally {
    handle.destroy();
    host.remove();
  }

  // 3) Web Component <kdoc-diff>
  const { defineKdocDiffElement } =
    await import("../dist/web-component/index.js");
  defineKdocDiffElement();
  const el = win.document.createElement("kdoc-diff") as HTMLElement & {
    base: unknown;
    left: unknown;
    right: unknown;
    readonlyBlockIds: readonly string[];
    threeWayDecisions?: KdocThreeWayMergeDecisions;
    setThreeWayDecision: (
      anchorId: string,
      choice: "current" | "incoming" | "base",
    ) => void;
    getThreeWayDecisions: () => KdocThreeWayMergeDecisions;
  };
  el.setAttribute("readonly-block-ids", "ro");
  el.base = base;
  el.left = left;
  el.right = right;
  win.document.body.appendChild(el);
  let wcEventDetail: { anchorId: string; choice: string } | null = null;
  el.addEventListener("kdoc-three-way-decision-change", (ev) => {
    wcEventDetail = (ev as CustomEvent).detail as {
      anchorId: string;
      choice: string;
    };
  });
  try {
    const sr = el.shadowRoot!;
    assert.ok(sr.querySelector("[data-diff-three-way-bar]"));
    el.setThreeWayDecision("blk-conf", "base");
    assert.equal(el.getThreeWayDecisions()["blk-conf"], "base");
    assert.equal(wcEventDetail?.["choice"], "base");
    assert.equal(wcEventDetail?.["anchorId"], "blk-conf");
  } finally {
    el.remove();
  }
});
