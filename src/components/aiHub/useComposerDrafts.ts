import { useCallback, useMemo, useRef, useState, type SetStateAction } from "react";
import { readStoredString } from "../../core/localState";
import {
  ComposerDrafts, consumeDraft, restoreDraft, DRAFT_STORAGE_KEY,
  type ComposerDraft, type DraftSlot, type DraftSnapshot,
} from "./composerDrafts";

export function useComposerDrafts(key: string, onSaveError: () => void) {
  const [store] = useState(() => new ComposerDrafts(readStoredString(DRAFT_STORAGE_KEY)));
  const [revision, redraw] = useState(0);
  const keyRef = useRef(key);
  keyRef.current = key;
  const onSaveErrorRef = useRef(onSaveError);
  onSaveErrorRef.current = onSaveError;

  const publish = useCallback((saveText: boolean) => {
    if (saveText) {
      try {
        localStorage.setItem(DRAFT_STORAGE_KEY, store.serialize());
      } catch {
        onSaveErrorRef.current();
      }
    }
    redraw((value) => value + 1);
  }, [store]);

  const update = useCallback((slot: DraftSlot, change: (value: ComposerDraft) => ComposerDraft) => {
    const previous = slot.value;
    if (store.update(slot, change)) publish(previous.text !== slot.value.text);
  }, [store, publish]);

  const currentSlot = useCallback(() => store.get(keyRef.current), [store]);
  const loadAttachments = async (slot: DraftSlot, load: () => Promise<void>) => {
    slot.pendingAttachments++;
    publish(false);
    try {
      await load();
    } finally {
      slot.pendingAttachments--;
      publish(false);
    }
  };
  const capture = useCallback((): DraftSnapshot => {
    const slot = currentSlot();
    return { slot, value: slot.value };
  }, [currentSlot]);

  const setText = useCallback((next: SetStateAction<string>) => {
    update(currentSlot(), (draft) => {
      const text = typeof next === "function" ? next(draft.text) : next;
      return text === draft.text ? draft : { ...draft, text };
    });
  }, [currentSlot, update]);

  return {
    current: store.read(key),
    currentSlot,
    loadAttachments,
    capture,
    update,
    setText,
    draftSessionIds: useMemo(() => store.sessionIds(), [store, revision]),
    consume: (snapshot: DraftSnapshot) => update(snapshot.slot, (draft) => consumeDraft(draft, snapshot.value)),
    restore: (snapshot: DraftSnapshot) => update(snapshot.slot, (draft) => restoreDraft(draft, snapshot.value)),
    promote: (slot: DraftSlot, id: string) => {
      const previousKey = slot.key;
      if (!store.promote(slot, id)) return;
      if (keyRef.current === previousKey) keyRef.current = slot.key;
      publish(Boolean(slot.value.text));
    },
    removeSessions: (ids: string[]) => {
      const removed = ids.map((id) => store.remove("session:" + id));
      if (removed.some(Boolean)) publish(true);
    },
  };
}
