// React hook wrapping the headless annotationThreadController (M2.4 / #15).
import { useMemo, useSyncExternalStore } from "react";
import {
  createAnnotationThreadController,
  type AnnotationThreadController,
  type AnnotationThreadControllerOptions,
} from "../core/annotationThreadController.ts";

export interface UseAnnotationThreadsOptions extends AnnotationThreadControllerOptions {
  controller?: AnnotationThreadController;
}

export function useAnnotationThreads(
  options: UseAnnotationThreadsOptions = {},
) {
  const {
    controller: externalController,
    initialThreads,
    initialFilter,
    initialActiveThreadId,
    now,
    generateId,
  } = options;

  const controller = useMemo(
    () =>
      externalController ??
      createAnnotationThreadController({
        initialThreads,
        initialFilter,
        initialActiveThreadId,
        now,
        generateId,
      }),
    // Only instantiate once when uncontrolled; externalController switches cleanly.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [externalController],
  );

  const snapshot = useSyncExternalStore(
    controller.subscribe,
    controller.getSnapshot,
    controller.getSnapshot,
  );

  return {
    controller,
    snapshot,
    threads: snapshot.threads,
    filteredThreads: snapshot.filteredThreads,
    activeThreadId: snapshot.activeThreadId,
    draftAnchor: snapshot.draftAnchor,
    filter: snapshot.filter,
    counts: snapshot.counts,
    createThread: controller.createThread,
    replyToThread: controller.replyToThread,
    resolveThread: controller.resolveThread,
    reopenThread: controller.reopenThread,
    deleteThread: controller.deleteThread,
    deleteComment: controller.deleteComment,
    syncResolvedAnchors: controller.syncResolvedAnchors,
    markThreadsDetached: controller.markThreadsDetached,
    setActiveThread: controller.setActiveThread,
    setDraftAnchor: controller.setDraftAnchor,
    setFilter: controller.setFilter,
  };
}
