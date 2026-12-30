// React hook binding the headless core find/replace plugin to UI panels (M2.4 / #15).
import { useCallback, useEffect, useRef, useState } from "react";
import type { Editor } from "@tiptap/core";
import {
  closeFindReplace,
  getFindReplaceState,
  replaceAllFindMatches,
  replaceCurrentFindMatch,
  setFindReplaceState,
  stepFindMatch,
  type FindReplacePluginState,
  type ReplaceAllFindMatchesResult,
  type ReplaceCurrentFindMatchResult,
} from "../core/findReplace.ts";

export type FindReplaceMode = "find" | "replace";

export interface FindReplaceFeedback {
  kind: "replaced_one" | "skipped_readonly" | "replaced_all" | "no_match";
  replacedCount?: number;
  skippedReadonlyCount?: number;
  totalMatches?: number;
}

export interface UseFindReplaceOptions {
  editor: Editor | null;
  enabled?: boolean;
  editable?: boolean;
  onClose?: () => void;
}

const DEFAULT_SNAPSHOT: FindReplacePluginState = {
  active: false,
  query: "",
  replacement: "",
  matchCase: false,
  wholeWord: false,
  useRegex: false,
  matches: [],
  activeIndex: -1,
  truncated: false,
  error: null,
  readonlyCount: 0,
  permissionVersion: 0,
};

function sameSnapshot(
  a: FindReplacePluginState,
  b: FindReplacePluginState,
): boolean {
  return (
    a.active === b.active &&
    a.query === b.query &&
    a.replacement === b.replacement &&
    a.matchCase === b.matchCase &&
    a.wholeWord === b.wholeWord &&
    a.useRegex === b.useRegex &&
    a.activeIndex === b.activeIndex &&
    a.truncated === b.truncated &&
    a.readonlyCount === b.readonlyCount &&
    a.permissionVersion === b.permissionVersion &&
    a.matches.length === b.matches.length &&
    a.error?.code === b.error?.code &&
    a.error?.message === b.error?.message
  );
}

export function useFindReplace({
  editor,
  enabled = true,
  editable = true,
  onClose,
}: UseFindReplaceOptions) {
  const [open, setOpen] = useState(false);
  const [mode, setMode] = useState<FindReplaceMode>("find");
  const [snapshot, setSnapshot] = useState<FindReplacePluginState>(
    () => getFindReplaceState(editor) ?? DEFAULT_SNAPSHOT,
  );
  const [feedback, setFeedback] = useState<FindReplaceFeedback | null>(null);
  const queryInputRef = useRef<HTMLInputElement | null>(null);
  const replaceInputRef = useRef<HTMLInputElement | null>(null);

  const syncFromEditor = useCallback(() => {
    const next = getFindReplaceState(editor) ?? DEFAULT_SNAPSHOT;
    setSnapshot((prev) => (sameSnapshot(prev, next) ? prev : next));
  }, [editor]);

  useEffect(() => {
    if (!editor || editor.isDestroyed) {
      setSnapshot(DEFAULT_SNAPSHOT);
      return undefined;
    }
    syncFromEditor();
    const handleTransaction = () => syncFromEditor();
    editor.on("transaction", handleTransaction);
    return () => {
      editor.off("transaction", handleTransaction);
    };
  }, [editor, syncFromEditor]);

  const openPanel = useCallback(
    (nextMode: FindReplaceMode = "find", seedQuery?: string) => {
      if (!enabled) return;
      const effectiveMode: FindReplaceMode = editable ? nextMode : "find";
      setMode(effectiveMode);
      setOpen(true);
      setFeedback(null);
      if (editor && !editor.isDestroyed) {
        const patch: { active: boolean; query?: string } = { active: true };
        if (seedQuery !== undefined) {
          patch.query = seedQuery;
        }
        setFindReplaceState(editor, patch);
        syncFromEditor();
      }
      requestAnimationFrame(() => {
        queryInputRef.current?.focus();
        queryInputRef.current?.select?.();
      });
    },
    [editable, editor, enabled, syncFromEditor],
  );

  const closePanel = useCallback(() => {
    setOpen(false);
    setFeedback(null);
    if (editor && !editor.isDestroyed) {
      closeFindReplace(editor);
      syncFromEditor();
      editor.view?.focus?.();
    }
    onClose?.();
  }, [editor, onClose, syncFromEditor]);

  const setQuery = useCallback(
    (query: string) => {
      setFeedback(null);
      if (!editor || editor.isDestroyed) return;
      setFindReplaceState(editor, { active: true, query });
      syncFromEditor();
    },
    [editor, syncFromEditor],
  );

  const setReplacement = useCallback(
    (replacement: string) => {
      setFeedback(null);
      if (!editor || editor.isDestroyed) return;
      setFindReplaceState(editor, { replacement });
      syncFromEditor();
    },
    [editor, syncFromEditor],
  );

  const toggleMatchCase = useCallback(() => {
    setFeedback(null);
    if (!editor || editor.isDestroyed) return;
    const current = getFindReplaceState(editor);
    setFindReplaceState(editor, {
      active: true,
      matchCase: !current?.matchCase,
    });
    syncFromEditor();
  }, [editor, syncFromEditor]);

  const toggleWholeWord = useCallback(() => {
    setFeedback(null);
    if (!editor || editor.isDestroyed) return;
    const current = getFindReplaceState(editor);
    setFindReplaceState(editor, {
      active: true,
      wholeWord: !current?.wholeWord,
    });
    syncFromEditor();
  }, [editor, syncFromEditor]);

  const toggleRegex = useCallback(() => {
    setFeedback(null);
    if (!editor || editor.isDestroyed) return;
    const current = getFindReplaceState(editor);
    setFindReplaceState(editor, {
      active: true,
      useRegex: !current?.useRegex,
    });
    syncFromEditor();
  }, [editor, syncFromEditor]);

  const findNext = useCallback(() => {
    if (!editor || editor.isDestroyed) return null;
    const match = stepFindMatch(editor, 1);
    syncFromEditor();
    return match;
  }, [editor, syncFromEditor]);

  const findPrev = useCallback(() => {
    if (!editor || editor.isDestroyed) return null;
    const match = stepFindMatch(editor, -1);
    syncFromEditor();
    return match;
  }, [editor, syncFromEditor]);

  const replaceCurrent = useCallback((): ReplaceCurrentFindMatchResult => {
    if (!editable || !editor || editor.isDestroyed) {
      return { replaced: false, skippedReadonly: false };
    }
    const result = replaceCurrentFindMatch(editor);
    if (result.replaced) {
      setFeedback({ kind: "replaced_one", replacedCount: 1 });
    } else if (result.skippedReadonly) {
      setFeedback({ kind: "skipped_readonly", skippedReadonlyCount: 1 });
    } else {
      setFeedback({ kind: "no_match" });
    }
    syncFromEditor();
    return result;
  }, [editable, editor, syncFromEditor]);

  const replaceAll = useCallback((): ReplaceAllFindMatchesResult => {
    if (!editable || !editor || editor.isDestroyed) {
      return { replacedCount: 0, skippedReadonlyCount: 0, totalMatches: 0 };
    }
    const result = replaceAllFindMatches(editor);
    setFeedback({
      kind: "replaced_all",
      replacedCount: result.replacedCount,
      skippedReadonlyCount: result.skippedReadonlyCount,
      totalMatches: result.totalMatches,
    });
    syncFromEditor();
    return result;
  }, [editable, editor, syncFromEditor]);

  return {
    open,
    mode,
    setMode,
    snapshot,
    feedback,
    queryInputRef,
    replaceInputRef,
    openPanel,
    closePanel,
    setQuery,
    setReplacement,
    toggleMatchCase,
    toggleWholeWord,
    toggleRegex,
    findNext,
    findPrev,
    replaceCurrent,
    replaceAll,
  };
}
