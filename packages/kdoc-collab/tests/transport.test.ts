import test from "node:test";
import assert from "node:assert/strict";
import * as Y from "yjs";
import { Awareness } from "y-protocols/awareness";
import {
  createBroadcastChannelTransport,
  createInMemoryCollabHub,
  createInMemoryCollabTransport,
} from "../src/transport.ts";

test("in-memory collab hub syncs updates, offline edits, reconnect, and out-of-order delivery", async () => {
  const hub = createInMemoryCollabHub();
  const docA = new Y.Doc();
  const docB = new Y.Doc();
  const awarenessA = new Awareness(docA);
  const awarenessB = new Awareness(docB);

  const statusesA: string[] = [];
  const transportA = createInMemoryCollabTransport(hub, {
    doc: docA,
    awareness: awarenessA,
    onStatusChange: (s) => statusesA.push(s),
  });
  const transportB = createInMemoryCollabTransport(hub, {
    doc: docB,
    awareness: awarenessB,
  });

  // Initial online sync
  docA.getText("t").insert(0, "hello");
  assert.equal(docB.getText("t").toString(), "hello");

  awarenessA.setLocalStateField("user", {
    id: "u-a",
    name: "Alice",
    color: "#1a5e48",
  });
  assert.equal(
    (awarenessB.getStates().get(docA.clientID)?.user as { name: string })?.name,
    "Alice",
  );

  // Disconnect both, make offline edits, verify isolation
  transportA.disconnect();
  transportB.disconnect();
  assert.equal(transportA.status, "disconnected");
  assert.equal(transportB.status, "disconnected");

  docA.getText("t").insert(5, " Alice");
  docB.getText("t").insert(0, "Bob: ");
  assert.equal(docA.getText("t").toString(), "hello Alice");
  assert.equal(docB.getText("t").toString(), "Bob: hello");

  // Reconnect and converge
  transportA.connect();
  transportB.connect();
  assert.equal(transportA.status, "connected");
  assert.equal(docA.getText("t").toString(), docB.getText("t").toString());
  assert.equal(docA.getText("t").toString(), "Bob: hello Alice");
  assert.ok(statusesA.includes("disconnected"));
  assert.ok(statusesA.includes("connected"));

  // Out-of-order delayed delivery
  const delayedHub = createInMemoryCollabHub({
    deliveryDelayMs: 25,
    shuffleOrder: true,
  });
  const docC = new Y.Doc();
  const docD = new Y.Doc();
  const tC = createInMemoryCollabTransport(delayedHub, { doc: docC });
  const tD = createInMemoryCollabTransport(delayedHub, { doc: docD });

  docC.getArray<string>("items").push(["a"]);
  docC.getArray<string>("items").push(["b"]);
  docD.getArray<string>("items").push(["c"]);
  await new Promise((resolve) => setTimeout(resolve, 90));

  assert.deepEqual([...docC.getArray<string>("items").toArray()].sort(), [
    "a",
    "b",
    "c",
  ]);
  assert.deepEqual(
    docC.getArray<string>("items").toArray(),
    docD.getArray<string>("items").toArray(),
  );

  transportA.destroy();
  transportB.destroy();
  tC.destroy();
  tD.destroy();
  docA.destroy();
  docB.destroy();
  docC.destroy();
  docD.destroy();
});

test("createBroadcastChannelTransport degrades gracefully when BroadcastChannel is unavailable", () => {
  const original = globalThis.BroadcastChannel;
  // @ts-expect-error testing unavailable runtime API
  globalThis.BroadcastChannel = undefined;
  try {
    const doc = new Y.Doc();
    const transport = createBroadcastChannelTransport("kdoc-test-unavailable", {
      doc,
      autoConnect: true,
    });
    assert.equal(transport.status, "disconnected");
    assert.doesNotThrow(() => transport.connect());
    assert.doesNotThrow(() => transport.disconnect());
    assert.doesNotThrow(() => transport.destroy());
    doc.destroy();
  } finally {
    globalThis.BroadcastChannel = original;
  }
});
