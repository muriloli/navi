import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../lib/store";

export interface Settings {
  position: "floating" | "notch";
  offsetY: number;
  scale: number;
  accentMode: "album" | "fixed";
  accentColor: string;
  glow: number;
  reducedMotion: boolean;
  adaptiveColor: boolean;
  showInFullscreen: boolean;
  material: "solid" | "glass";
  hideInApps: string[];
  modules: Record<string, boolean>;
  shortcut: string;
  chatShortcut: string;
  aiModel: string;
  aiEffort: "low" | "medium" | "high";
  vaultPath: string;
  apps: Record<string, string>;
  mcpServers: Record<string, unknown>;
  claudeCodePermissionMode: "default" | "acceptEdits" | "plan";
  focusDnd: boolean;
  voiceShortcut: string;
  voiceAutoStop: boolean;
  wakeWord: boolean;
  whatsappLinked: boolean;
  voiceVocabulary: string;
  googleClientId: string;
  googleAccounts: string[];
  gmailMuted: string[];
  spotifyClientId: string;
  spotifyUser: string;
  musicByApp: Record<string, string>;
  spotifyTasteMonth: string;
}

export const defaultSettings: Settings = {
  position: "floating",
  offsetY: 8,
  scale: 1,
  accentMode: "album",
  accentColor: "#0A84FF",
  glow: 0.6,
  reducedMotion: false,
  adaptiveColor: true,
  showInFullscreen: false,
  material: "solid",
  hideInApps: [],
  modules: {},
  shortcut: "Alt+Shift+Space",
  chatShortcut: "Alt+Shift+KeyC",
  aiModel: "claude-opus-5-5",
  aiEffort: "medium",
  vaultPath: "",
  apps: {},
  mcpServers: {},
  claudeCodePermissionMode: "acceptEdits",
  focusDnd: true,
  voiceShortcut: "Alt+Shift+KeyV",
  voiceAutoStop: true,
  wakeWord: false,
  whatsappLinked: false,
  voiceVocabulary: "",
  googleClientId: "",
  googleAccounts: [],
  gmailMuted: [],
  spotifyClientId: "",
  spotifyUser: "",
  musicByApp: {},
  spotifyTasteMonth: "",
};

const store = createStore<Settings>(defaultSettings);
const set = (saved: Partial<Settings>) => store.set({ ...defaultSettings, ...saved });

invoke<Partial<Settings>>("load_settings").then(set);
listen<Partial<Settings>>("settings://changed", (e) => set(e.payload));

export const useSettings = store.use;
export const getSettings = store.get;

let saveTimer: ReturnType<typeof setTimeout> | undefined;

/** Applies locally right away; persists (and broadcasts to other windows) debounced. */
export function updateSettings(patch: Partial<Settings>) {
  store.set((s) => ({ ...s, ...patch }));
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => invoke("save_settings", { settings: store.get() }), 250);
}

export const isModuleEnabled = (s: Settings, id: string) => s.modules[id] !== false;
