import * as Y from "yjs";
import {
  applyAwarenessUpdate,
  encodeAwarenessUpdate,
  type Awareness,
} from "y-protocols/awareness";
import type {
  KdocCollabConnectionStatus,
  KdocCollabTransport,
} from "./types.ts";

export const KDOC_COLLAB_TRANSPORT_ORIGIN = Symbol("kdoc-collab-transport");

export interface InMemoryCollabHubOptions {
  /** Optional simulated network delay (ms) per message delivery. */
  deliveryDelayMs?: number;
  /** When true with deliveryDelayMs > 0, delivers queued updates out of order. */
  shuffleOrder?: boolean;
}

interface HubClientEntry {
  doc: Y.Doc;
  awareness?: Awareness;
  connected: boolean;
}

export interface InMemoryCollabHub {
  readonly clients: ReadonlySet<HubClientEntry>;
  readonly options: InMemoryCollabHubOptions;
  addClient(entry: HubClientEntry): void;
  removeClient(entry: HubClientEntry): void;
  cancelPending(entry: HubClientEntry): void;
  syncPair(a: HubClientEntry, b: HubClientEntry): void;
  broadcastDocUpdate(sender: HubClientEntry, update: Uint8Array): void;
  broadcastAwarenessUpdate(sender: HubClientEntry, update: Uint8Array): void;
  flush(): Promise<void>;
  destroy(): void;
}

interface PendingDelivery {
  participants: readonly HubClientEntry[];
  promise: Promise<void>;
  cancel: () => void;
}

export function createInMemoryCollabHub(
  options: InMemoryCollabHubOptions = {},
): InMemoryCollabHub {
  const clients = new Set<HubClientEntry>();
  const pendingDeliveries = new Set<PendingDelivery>();
  let deliverySeq = 0;

  const scheduleDelivery = (
    participants: readonly HubClientEntry[],
    fn: () => void,
  ) => {
    const baseDelay = options.deliveryDelayMs ?? 0;
    if (baseDelay <= 0) {
      fn();
      return;
    }
    deliverySeq += 1;
    const jitter = options.shuffleOrder
      ? ((deliverySeq * 17) % 3) * Math.max(1, Math.floor(baseDelay / 2))
      : 0;
    const delay = options.shuffleOrder
      ? Math.max(1, baseDelay - jitter)
      : baseDelay;
    let entry!: PendingDelivery;
    const promise = new Promise<void>((resolve) => {
      let settled = false;
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        pendingDeliveries.delete(entry);
        fn();
        resolve();
      }, delay);
      entry = {
        participants,
        promise: Promise.resolve(),
        cancel: () => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          pendingDeliveries.delete(entry);
          resolve();
        },
      };
    });
    entry.promise = promise;
    pendingDeliveries.add(entry);
  };

  const cancelPending = (target: HubClientEntry) => {
    for (const delivery of Array.from(pendingDeliveries)) {
      if (delivery.participants.includes(target)) {
        delivery.cancel();
      }
    }
  };

  const syncPair = (a: HubClientEntry, b: HubClientEntry) => {
    if (!a.connected || !b.connected) return;
    if (!clients.has(a) || !clients.has(b)) return;
    const svA = Y.encodeStateVector(a.doc);
    const svB = Y.encodeStateVector(b.doc);
    const diffForB = Y.encodeStateAsUpdate(a.doc, svB);
    const diffForA = Y.encodeStateAsUpdate(b.doc, svA);
    scheduleDelivery([a, b], () => {
      if (a.connected && b.connected && clients.has(a) && clients.has(b)) {
        Y.applyUpdate(b.doc, diffForB, KDOC_COLLAB_TRANSPORT_ORIGIN);
      }
    });
    scheduleDelivery([a, b], () => {
      if (a.connected && b.connected && clients.has(a) && clients.has(b)) {
        Y.applyUpdate(a.doc, diffForA, KDOC_COLLAB_TRANSPORT_ORIGIN);
      }
    });
    if (a.awareness && b.awareness) {
      const aClients = Array.from(a.awareness.getStates().keys());
      const bClients = Array.from(b.awareness.getStates().keys());
      if (aClients.length > 0) {
        const awA = encodeAwarenessUpdate(a.awareness, aClients);
        scheduleDelivery([a, b], () => {
          if (a.connected && b.connected && b.awareness) {
            applyAwarenessUpdate(
              b.awareness,
              awA,
              KDOC_COLLAB_TRANSPORT_ORIGIN,
            );
          }
        });
      }
      if (bClients.length > 0) {
        const awB = encodeAwarenessUpdate(b.awareness, bClients);
        scheduleDelivery([a, b], () => {
          if (a.connected && b.connected && a.awareness) {
            applyAwarenessUpdate(
              a.awareness,
              awB,
              KDOC_COLLAB_TRANSPORT_ORIGIN,
            );
          }
        });
      }
    }
  };

  return {
    clients,
    options,
    addClient(entry) {
      clients.add(entry);
      if (entry.connected) {
        for (const peer of clients) {
          if (peer !== entry && peer.connected) {
            syncPair(entry, peer);
          }
        }
      }
    },
    removeClient(entry) {
      cancelPending(entry);
      clients.delete(entry);
    },
    cancelPending,
    syncPair,
    broadcastDocUpdate(sender, update) {
      if (!sender.connected || !clients.has(sender)) return;
      for (const peer of clients) {
        if (peer === sender || !peer.connected) continue;
        scheduleDelivery([sender, peer], () => {
          if (
            sender.connected &&
            peer.connected &&
            clients.has(sender) &&
            clients.has(peer)
          ) {
            Y.applyUpdate(peer.doc, update, KDOC_COLLAB_TRANSPORT_ORIGIN);
          }
        });
      }
    },
    broadcastAwarenessUpdate(sender, update) {
      if (!sender.connected || !clients.has(sender)) return;
      for (const peer of clients) {
        if (peer === sender || !peer.connected || !peer.awareness) continue;
        scheduleDelivery([sender, peer], () => {
          if (
            sender.connected &&
            peer.connected &&
            peer.awareness &&
            clients.has(sender) &&
            clients.has(peer)
          ) {
            applyAwarenessUpdate(
              peer.awareness,
              update,
              KDOC_COLLAB_TRANSPORT_ORIGIN,
            );
          }
        });
      }
    },
    async flush() {
      while (pendingDeliveries.size > 0) {
        await Promise.all(
          Array.from(pendingDeliveries, (delivery) => delivery.promise),
        );
      }
    },
    destroy() {
      for (const delivery of Array.from(pendingDeliveries)) {
        delivery.cancel();
      }
      clients.clear();
    },
  };
}

export interface InMemoryCollabTransportOptions {
  doc: Y.Doc;
  awareness?: Awareness;
  autoConnect?: boolean;
  onStatusChange?: (status: KdocCollabConnectionStatus) => void;
}

export function createInMemoryCollabTransport(
  hub: InMemoryCollabHub,
  options: InMemoryCollabTransportOptions,
): KdocCollabTransport {
  const { doc, awareness } = options;
  const listeners = new Set<(status: KdocCollabConnectionStatus) => void>();
  if (options.onStatusChange) {
    listeners.add(options.onStatusChange);
  }
  let status: KdocCollabConnectionStatus =
    options.autoConnect === false ? "disconnected" : "connected";
  let destroyed = false;

  const entry: HubClientEntry = {
    doc,
    awareness,
    connected: status === "connected",
  };

  const emitStatus = (next: KdocCollabConnectionStatus) => {
    if (status === next) return;
    status = next;
    for (const listener of listeners) {
      listener(next);
    }
  };

  const handleDocUpdate = (update: Uint8Array, origin: unknown) => {
    if (destroyed || !entry.connected) return;
    if (origin === KDOC_COLLAB_TRANSPORT_ORIGIN) return;
    hub.broadcastDocUpdate(entry, update);
  };

  const handleAwarenessUpdate = (
    changes: { added: number[]; updated: number[]; removed: number[] },
    origin: unknown,
  ) => {
    if (destroyed || !entry.connected || !awareness) return;
    if (origin === KDOC_COLLAB_TRANSPORT_ORIGIN) return;
    const changed = changes.added.concat(changes.updated, changes.removed);
    if (changed.length === 0) return;
    hub.broadcastAwarenessUpdate(
      entry,
      encodeAwarenessUpdate(awareness, changed),
    );
  };

  doc.on("update", handleDocUpdate);
  awareness?.on("update", handleAwarenessUpdate);
  hub.addClient(entry);

  return {
    get status() {
      return status;
    },
    connect() {
      if (destroyed || entry.connected) return;
      entry.connected = true;
      emitStatus("connected");
      for (const peer of hub.clients) {
        if (peer !== entry && peer.connected) {
          hub.syncPair(entry, peer);
        }
      }
    },
    disconnect() {
      if (destroyed || !entry.connected) return;
      entry.connected = false;
      hub.cancelPending(entry);
      emitStatus("disconnected");
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      entry.connected = false;
      doc.off("update", handleDocUpdate);
      awareness?.off("update", handleAwarenessUpdate);
      hub.removeClient(entry);
      emitStatus("disconnected");
      listeners.clear();
    },
    onStatusChange(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

export interface BroadcastChannelTransportOptions {
  doc: Y.Doc;
  awareness?: Awareness;
  autoConnect?: boolean;
  onStatusChange?: (status: KdocCollabConnectionStatus) => void;
}

type BroadcastMessage =
  | { type: "sync-request"; senderId: number; stateVector: Uint8Array }
  | { type: "sync-update"; senderId: number; update: Uint8Array }
  | { type: "awareness-update"; senderId: number; update: Uint8Array };

/**
 * Zero-server cross-tab collaboration transport powered by BroadcastChannel.
 * Degrades cleanly to "disconnected" when BroadcastChannel is unavailable.
 */
export function createBroadcastChannelTransport(
  channelName: string,
  options: BroadcastChannelTransportOptions,
): KdocCollabTransport {
  const { doc, awareness } = options;
  const listeners = new Set<(status: KdocCollabConnectionStatus) => void>();
  if (options.onStatusChange) {
    listeners.add(options.onStatusChange);
  }
  const hasBroadcastChannel = typeof globalThis.BroadcastChannel === "function";
  let status: KdocCollabConnectionStatus = "disconnected";
  let channel: BroadcastChannel | null = null;
  let destroyed = false;

  const emitStatus = (next: KdocCollabConnectionStatus) => {
    if (status === next) return;
    status = next;
    for (const listener of listeners) {
      listener(next);
    }
  };

  const handleDocUpdate = (update: Uint8Array, origin: unknown) => {
    if (!channel || destroyed || origin === KDOC_COLLAB_TRANSPORT_ORIGIN) {
      return;
    }
    const msg: BroadcastMessage = {
      type: "sync-update",
      senderId: doc.clientID,
      update,
    };
    channel.postMessage(msg);
  };

  const handleAwarenessUpdate = (
    changes: { added: number[]; updated: number[]; removed: number[] },
    origin: unknown,
  ) => {
    if (
      !channel ||
      !awareness ||
      destroyed ||
      origin === KDOC_COLLAB_TRANSPORT_ORIGIN
    ) {
      return;
    }
    const changed = changes.added.concat(changes.updated, changes.removed);
    if (changed.length === 0) return;
    const msg: BroadcastMessage = {
      type: "awareness-update",
      senderId: doc.clientID,
      update: encodeAwarenessUpdate(awareness, changed),
    };
    channel.postMessage(msg);
  };

  const handleMessage = (event: MessageEvent<unknown>) => {
    if (destroyed || !channel) return;
    const data = event.data as BroadcastMessage | null;
    if (!data || typeof data !== "object" || data.senderId === doc.clientID) {
      return;
    }
    if (
      data.type === "sync-request" &&
      data.stateVector instanceof Uint8Array
    ) {
      const diff = Y.encodeStateAsUpdate(doc, data.stateVector);
      channel.postMessage({
        type: "sync-update",
        senderId: doc.clientID,
        update: diff,
      } satisfies BroadcastMessage);
      if (awareness) {
        const ids = Array.from(awareness.getStates().keys());
        if (ids.length > 0) {
          channel.postMessage({
            type: "awareness-update",
            senderId: doc.clientID,
            update: encodeAwarenessUpdate(awareness, ids),
          } satisfies BroadcastMessage);
        }
      }
      return;
    }
    if (data.type === "sync-update" && data.update instanceof Uint8Array) {
      Y.applyUpdate(doc, data.update, KDOC_COLLAB_TRANSPORT_ORIGIN);
      return;
    }
    if (
      data.type === "awareness-update" &&
      awareness &&
      data.update instanceof Uint8Array
    ) {
      applyAwarenessUpdate(
        awareness,
        data.update,
        KDOC_COLLAB_TRANSPORT_ORIGIN,
      );
    }
  };

  const connect = () => {
    if (destroyed || !hasBroadcastChannel || channel) return;
    channel = new globalThis.BroadcastChannel(channelName);
    channel.addEventListener("message", handleMessage);
    doc.on("update", handleDocUpdate);
    awareness?.on("update", handleAwarenessUpdate);
    emitStatus("connected");
    channel.postMessage({
      type: "sync-request",
      senderId: doc.clientID,
      stateVector: Y.encodeStateVector(doc),
    } satisfies BroadcastMessage);
  };

  const disconnect = () => {
    if (!channel) {
      emitStatus("disconnected");
      return;
    }
    doc.off("update", handleDocUpdate);
    awareness?.off("update", handleAwarenessUpdate);
    channel.removeEventListener("message", handleMessage);
    channel.close();
    channel = null;
    emitStatus("disconnected");
  };

  if (options.autoConnect !== false) {
    connect();
  }

  return {
    get status() {
      return status;
    },
    connect,
    disconnect,
    destroy() {
      if (destroyed) return;
      destroyed = true;
      disconnect();
      listeners.clear();
    },
    onStatusChange(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
