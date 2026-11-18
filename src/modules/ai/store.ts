import { Channel, invoke } from "@tauri-apps/api/core";
import { createStore } from "../../lib/store";
import { islandState } from "../../island/state";
import { getSettings } from "../../settings/store";

export interface ChatMessage {
  id: number;
  role: "user" | "assistant";
  text: string;
  tools: string[];
  error?: string;
}

export interface Confirmation {
  id: number;
  title: string;
  detail: string;
}

type AiEvent =
  | { type: "text"; text: string }
  | { type: "tool"; label: string }
  | { type: "confirm"; id: number; title: string; detail: string }
  | { type: "confirmResolved"; id: number };

interface Chat {
  messages: ChatMessage[];
  busy: boolean;
  confirm: Confirmation | null;
  /** Bumped to ask the chat input to take focus. */
  focusTick: number;
  listening: boolean;
  /** Status shown in the input while listening ("Transcrevendo…"). */
  heard: string;
  voiceError: string;
  /** Text in the input; dictation lands here so it can be reviewed before sending. */
  draft: string;
  /** Messages typed while a reply was running, sent in order once it ends. */
  queue: { id: number; text: string }[];
}

const store = createStore<Chat>({
  messages: [],
  busy: false,
  confirm: null,
  focusTick: 0,
  listening: false,
  heard: "",
  voiceError: "",
  draft: "",
  queue: [],
});
export const useChat = store.use;

let nextId = 1;
const doneListeners = new Set<(reply: string) => void>();
export const onReplyDone = (fn: (reply: string) => void) => doneListeners.add(fn);

function updateLast(fn: (m: ChatMessage) => ChatMessage) {
  store.set((s) => ({ ...s, messages: s.messages.map((m, i) => (i === s.messages.length - 1 ? fn(m) : m)) }));
}

export function requestFocus() {
  store.set((s) => ({ ...s, focusTick: s.focusTick + 1 }));
}

export const setDraft = (draft: string) => store.set((s) => ({ ...s, draft }));

export const unqueue = (id: number) => store.set((s) => ({ ...s, queue: s.queue.filter((q) => q.id !== id) }));

/** Sends now, or queues it behind the reply that is still running. */
export async function send(text: string) {
  const prompt = text.trim();
  if (!prompt) return;
  if (store.get().busy) {
    store.set((s) => ({ ...s, queue: [...s.queue, { id: nextId++, text: prompt }] }));
    return;
  }
  store.set((s) => ({
    ...s,
    busy: true,
    messages: [
      ...s.messages,
      { id: nextId++, role: "user", text: prompt, tools: [] },
      { id: nextId++, role: "assistant", text: "", tools: [] },
    ],
  }));

  // Text after a tool call starts a new paragraph.
  let afterTool = false;
  const channel = new Channel<AiEvent>();
  channel.onmessage = (e) => {
    if (e.type === "text") {
      updateLast((m) => ({ ...m, text: m.text + (afterTool && m.text ? "\n\n" : "") + e.text }));
      afterTool = false;
    } else if (e.type === "tool") {
      updateLast((m) => ({ ...m, tools: [...m.tools, e.label] }));
      afterTool = true;
    } else if (e.type === "confirm") {
      store.set((s) => ({ ...s, confirm: { id: e.id, title: e.title, detail: e.detail } }));
      islandState.set((s) => ({ ...s, pinned: true, tab: "ai" }));
    } else {
      store.set((s) => (s.confirm?.id === e.id ? { ...s, confirm: null } : s));
    }
  };

  try {
    await invoke("ai_send", { text: prompt, onEvent: channel });
    const { messages } = store.get();
    const reply = messages[messages.length - 1]?.text ?? "";
    doneListeners.forEach((fn) => fn(reply));
  } catch (err) {
    updateLast((m) => ({ ...m, error: String(err) }));
  } finally {
    store.set((s) => ({ ...s, busy: false, confirm: null }));
  }
  const [next, ...rest] = store.get().queue;
  if (next) {
    store.set((s) => ({ ...s, queue: rest }));
    send(next.text);
  }
}

export function cancel() {
  invoke("ai_cancel");
  updateLast((m) => (m.role === "assistant" && !m.text ? { ...m, error: "Interrompido." } : m));
}

export function reset() {
  invoke("ai_reset");
  store.set((s) => ({ ...s, messages: [], confirm: null, queue: [] }));
}

export function answer(allow: boolean) {
  const confirm = store.get().confirm;
  if (!confirm) return;
  invoke("ai_confirm", { id: confirm.id, allow });
  store.set((s) => ({ ...s, confirm: null }));
}

export const hasApiKey = () => invoke<boolean>("has_secret", { name: "anthropic_api_key" });

const lockIsland = (locked: boolean) => islandState.set((s) => ({ ...s, locked, ...(locked ? { tab: "ai", pinned: true } : {}) }));

/** Wake phrase: starts listening unless the chat is already listening or answering. */
export function wake() {
  if (!store.get().listening && !store.get().busy) listen();
}

/** Toggles listening: the first call starts, a second one ends early. What was heard goes into the input to review. */
export async function listen() {
  if (store.get().listening) {
    invoke("voice_stop");
    return;
  }
  store.set((s) => ({ ...s, listening: true, heard: "", voiceError: "" }));
  lockIsland(true);
  const status = new Channel<string>();
  status.onmessage = () => store.set((s) => ({ ...s, heard: "Transcrevendo…" }));
  try {
    const text = await invoke<string>("voice_listen", { onStatus: status, autoStop: getSettings().voiceAutoStop });
    store.set((s) => ({ ...s, listening: false, heard: "", draft: [s.draft.trim(), text.trim()].filter(Boolean).join(" ") }));
    if (text.trim()) {
      islandState.set((s) => ({ ...s, pinned: true, tab: "ai" }));
      requestFocus();
    }
  } catch (err) {
    store.set((s) => ({ ...s, listening: false, heard: "", voiceError: String(err) }));
    setTimeout(() => store.set((s) => ({ ...s, voiceError: "" })), 6000);
  } finally {
    lockIsland(false);
  }
}
