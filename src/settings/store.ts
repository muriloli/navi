import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../lib/store";

export interface DisplayProfile {
  id: string;
  name: string;
  /** Brightness as a gamma curve: 1 is neutral, above 1 lifts shadows and midtones. */
  gamma: number;
  /** 1 is neutral. */
  contrast: number;
}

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
  /** Dock along the bottom of the screen in place of the Windows taskbar. */
  dock: boolean;
  dockIconSize: number;
  dockMagnify: boolean;
  /** Magnified size as a multiple of the icon size. */
  dockZoom: number;
  dockLabels: boolean;
  dockGap: number;
  /** Space between the icons and the edge of the bar. */
  dockPadding: number;
  /** Distance from the bottom of the screen. */
  dockMargin: number;
  dockOpacity: number;
  /** Maximized windows stop above the dock instead of going under it. */
  dockReserve: boolean;
  /** Process names (without .exe) asked to close when the game mode turns on. */
  gameModeClose: string[];
  /** The user read and accepted what the game mode does to other processes. */
  gameModeAccepted: boolean;
  displayProfiles: DisplayProfile[];
  /** Id of the profile picked by hand; empty keeps the original picture. */
  displayProfile: string;
  /** Process name (without .exe) → id of the profile applied while that app is focused. */
  displayByApp: Record<string, string>;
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
  discordClientId: string;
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
  dock: false,
  dockIconSize: 48,
  dockMagnify: true,
  dockZoom: 1.6,
  dockLabels: true,
  dockGap: 6,
  dockPadding: 8,
  dockMargin: 6,
  dockOpacity: 0.55,
  dockReserve: true,
  gameModeClose: [],
  gameModeAccepted: false,
  displayProfiles: [
    { id: "jogo", name: "Jogo", gamma: 1.3, contrast: 1.05 },
    { id: "noite", name: "Noite", gamma: 0.85, contrast: 0.95 },
  ],
  displayProfile: "",
  displayByApp: {},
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
  discordClientId: "",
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
