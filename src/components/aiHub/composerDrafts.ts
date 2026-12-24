import { pathKey } from "../../core/pathUtils";
import type { AskAttachment } from "../../lib/askAttachments";

export const DRAFT_STORAGE_KEY = "qa-composer-drafts-v1";

export type ComposerDraft = { text: string; attachments: AskAttachment[]; attachmentNotice?: string };
export type DraftSlot = { key: string; value: ComposerDraft; pendingAttachments: number };
export type DraftSnapshot = { slot: DraftSlot; value: ComposerDraft };

const empty: ComposerDraft = { text: "", attachments: [] };

export function composerDraftKey(sessionId: string | null, workspace: string): string {
  if (sessionId) return "session:" + sessionId;
  const path = pathKey(workspace);
  return path ? "workspace:" + path : "general";
}

/** Slots follow the first message into its saved session. Late reads keep their original slot. */
export class ComposerDrafts {
  private readonly slots = new Map<string, DraftSlot>();

  constructor(saved: string) {
    try {
      const entries: unknown = JSON.parse(saved);
      if (!Array.isArray(entries)) return;
      for (const entry of entries) {
        if (Array.isArray(entry) && typeof entry[0] === "string" && typeof entry[1] === "string" && entry[1]) {
          this.get(entry[0]).value = { ...empty, text: entry[1] };
        }
      }
    } catch {
      // Ignore malformed local data.
    }
  }

  read(key: string): ComposerDraft {
    return this.slots.get(key)?.value ?? empty;
  }

  get(key: string): DraftSlot {
    let slot = this.slots.get(key);
    if (!slot) {
      slot = { key, value: empty, pendingAttachments: 0 };
      this.slots.set(key, slot);
    }
    return slot;
  }

  update(slot: DraftSlot, change: (draft: ComposerDraft) => ComposerDraft): boolean {
    if (this.slots.get(slot.key) !== slot) return false;
    const next = change(slot.value);
    if (slot.value === next) return false;
    slot.value = next;
    return true;
  }

  promote(slot: DraftSlot, id: string): boolean {
    if (this.slots.get(slot.key) !== slot || slot.key.startsWith("session:")) return false;
    this.slots.delete(slot.key);
    slot.key = composerDraftKey(id, "");
    this.slots.set(slot.key, slot);
    return true;
  }

  remove(key: string): boolean {
    return this.slots.delete(key);
  }

  serialize(): string {
    return JSON.stringify([...this.slots].flatMap(([key, { value }]) => value.text ? [[key, value.text]] : []));
  }

  sessionIds(): ReadonlySet<string> {
    return new Set([...this.slots].flatMap(([key, { value }]) => (
      key.startsWith("session:") && (value.text.trim() || value.attachments.length) ? [key.slice(8)] : []
    )));
  }
}

/** The retry owns exactly the restored content. New typing or attachments take precedence. */
export function consumeDraft(current: ComposerDraft, snapshot: ComposerDraft): ComposerDraft {
  return current === snapshot ? empty : current;
}

export function restoreDraft(current: ComposerDraft, snapshot: ComposerDraft): ComposerDraft {
  return !current.text && current.attachments.length === 0 ? snapshot : current;
}
