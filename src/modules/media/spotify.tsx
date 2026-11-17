import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Music } from "lucide-react";
import { createStore } from "../../lib/store";
import { dismissActivity, showActivity } from "../../island/activities";
import { getSettings, isModuleEnabled, updateSettings } from "../../settings/store";
import { onMediaState, type MediaState } from "./store";

interface NowPlaying {
  id: string;
  name: string;
  liked: boolean;
  next: string | null;
  queue: { title: string; artist: string; image: string | null }[];
}

export interface LyricLine {
  /** Start in ms; -1 when the lyrics have no timing. */
  at: number;
  text: string;
}

interface Spotify {
  now: NowPlaying | null;
  lyrics: LyricLine[] | null;
}

const store = createStore<Spotify>({ now: null, lyrics: null });
export const useSpotify = store.use;

const TASTE_CHECK_MS = 3_600_000;

export const isSpotify = (state: MediaState | null) => !!state?.app.toLowerCase().includes("spotify");
const connected = () => !!getSettings().spotifyUser;

export function parseLyrics(text: string): LyricLine[] {
  const timed = text.split("\n").flatMap((line) => {
    const m = line.match(/^\[(\d+):(\d+(?:\.\d+)?)\]\s?(.*)$/);
    return m ? [{ at: Math.round((Number(m[1]) * 60 + Number(m[2])) * 1000), text: m[3] }] : [];
  });
  return timed.length ? timed : text.split("\n").map((text) => ({ at: -1, text }));
}

let track = "";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The Web API can lag the system media overlay by a second or two after a skip. */
async function spotifyNow(title: string) {
  for (let attempt = 0; attempt < 4; attempt++) {
    const now = await invoke<NowPlaying | null>("spotify_now").catch(() => null);
    if (now?.name === title) return now;
    await sleep(1500);
  }
  return null;
}

async function refresh(state: MediaState) {
  const key = `${state.title} — ${state.artist}`;
  const [now, lyrics] = await Promise.all([
    isSpotify(state) && connected() ? spotifyNow(state.title) : null,
    invoke<string | null>("lyrics", { title: state.title, artist: state.artist, album: state.album, durationMs: state.durationMs })
      .then((t) => (t ? parseLyrics(t) : null))
      .catch(() => null),
  ]);
  if (key === track) store.set({ now, lyrics });
}

export const spotifyControls = {
  async toggleLike() {
    const { now } = store.get();
    if (!now) return;
    store.set((s) => ({ ...s, now: { ...now, liked: !now.liked } }));
    await invoke("spotify_like", { id: now.id, like: !now.liked }).catch(() =>
      store.set((s) => ({ ...s, now: { ...now } })),
    );
  },
};

function SuggestActivity({ app, uri, name }: { app: string; uri: string; name: string }) {
  const play = () => invoke("spotify_play", { uri }).finally(() => dismissActivity("spotify:suggest"));
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <Music size={22} strokeWidth={1.75} className="shrink-0 text-[#1DB954]" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13.5px] font-semibold">{name}</div>
        <div className="truncate text-[12px] text-white/50">Abriu o {app}</div>
      </div>
      <button onClick={play} className="shrink-0 rounded-lg bg-[#1DB954] px-3 py-1 text-[12px] font-medium text-black">
        Tocar
      </button>
    </div>
  );
}

const currentMonth = () => new Date().toISOString().slice(0, 7);

/** Once a month, appends the month's tops to the taste note in Obsidian. */
function checkTaste() {
  const s = getSettings();
  if (!connected() || !isModuleEnabled(s, "spotify")) return;
  const month = currentMonth();
  if (!s.spotifyTasteMonth) return updateSettings({ spotifyTasteMonth: month });
  if (s.spotifyTasteMonth === month) return;
  invoke("spotify_taste_update").then(() => updateSettings({ spotifyTasteMonth: month }), console.error);
}

export function startSpotify() {
  onMediaState((state) => {
    const key = state ? `${state.title} — ${state.artist}` : "";
    if (key === track) return;
    track = key;
    store.set({ now: null, lyrics: null });
    if (state) refresh(state);
  });
  listen<{ app: string; uri: string; name: string }>("spotify://suggest", ({ payload }) =>
    showActivity({ id: "spotify:suggest", width: 380, height: 70, durationMs: 9000, content: <SuggestActivity {...payload} /> }),
  );
  setTimeout(checkTaste, 15_000);
  setInterval(checkTaste, TASTE_CHECK_MS);
}
