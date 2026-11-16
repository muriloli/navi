import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../../lib/store";

export interface MediaState {
  title: string;
  artist: string;
  album: string;
  app: string;
  isPlaying: boolean;
  positionMs: number;
  durationMs: number;
  updatedAtMs: number;
  artId: number;
}

interface Media {
  state: MediaState | null;
  art: string | null;
  /** Dominant color of the artwork as "r g b" (CSS color-4 syntax). */
  accent: string | null;
}

const store = createStore<Media>({ state: null, art: null, accent: null });
export const useMedia = store.use;
export const getMedia = store.get;

const trackListeners = new Set<(m: Media) => void>();
export const onTrackChange = (fn: (m: Media) => void) => trackListeners.add(fn);
const stateListeners = new Set<(state: MediaState | null) => void>();
export const onMediaState = (fn: (state: MediaState | null) => void) => stateListeners.add(fn);

/** Saturation-weighted average, so a vivid detail wins over a large grey background. */
async function dominantColor(url: string): Promise<string | null> {
  const img = new Image();
  img.src = url;
  await img.decode();
  const size = 24;
  const ctx = Object.assign(document.createElement("canvas"), { width: size, height: size }).getContext("2d")!;
  ctx.drawImage(img, 0, 0, size, size);
  const px = ctx.getImageData(0, 0, size, size).data;
  let r = 0, g = 0, b = 0, total = 0;
  for (let i = 0; i < px.length; i += 4) {
    const max = Math.max(px[i], px[i + 1], px[i + 2]);
    const min = Math.min(px[i], px[i + 1], px[i + 2]);
    const w = (max ? (max - min) / max : 0) ** 2 * (max / 255) + 0.002;
    r += px[i] * w;
    g += px[i + 1] * w;
    b += px[i + 2] * w;
    total += w;
  }
  if (!total) return null;
  // Lift dark results so the glow stays visible on the black pill.
  const lift = 220 / Math.max(r / total, g / total, b / total, 1);
  const c = [r, g, b].map((v) => Math.min(255, Math.round((v / total) * Math.max(lift, 1))));
  return c.join(" ");
}

let artId = -1;
// Players often switch the title while paused and resume a moment later, so a track is
// announced the first time it is seen playing rather than on the title change itself.
let announcedTrack: string | null = null;

async function apply(state: MediaState | null) {
  const prev = store.get();
  let { art, accent } = prev;

  if (!state) {
    art = accent = null;
    artId = -1;
  } else if (state.artId !== artId) {
    artId = state.artId;
    const bytes = await invoke<ArrayBuffer>("media_art");
    if (art) URL.revokeObjectURL(art);
    art = bytes.byteLength ? URL.createObjectURL(new Blob([bytes])) : null;
    accent = art ? await dominantColor(art).catch(() => null) : null;
  }

  const next = { state, art, accent };
  store.set(next);
  stateListeners.forEach((fn) => fn(state));
  const track = state && `${state.title} — ${state.artist}`;
  if (state?.isPlaying && track !== announcedTrack) {
    if (announcedTrack !== null) trackListeners.forEach((fn) => fn(next));
    announcedTrack = track;
  }
}

let queue = Promise.resolve();
const enqueue = (state: MediaState | null) => (queue = queue.then(() => apply(state)).catch(console.error));

export function startMedia() {
  invoke<MediaState | null>("media_state").then(enqueue);
  listen<MediaState | null>("media://state", (e) => enqueue(e.payload));
}

/** Current playback position, extrapolated from the last SMTC sample while playing. */
export function positionAt(state: MediaState, now: number) {
  const elapsed = state.isPlaying ? now - state.updatedAtMs : 0;
  return Math.min(Math.max(state.positionMs + elapsed, 0), state.durationMs || Infinity);
}

export const mediaControls = {
  playPause: () => invoke("media_play_pause"),
  next: () => invoke("media_next"),
  previous: () => invoke("media_previous"),
  seek: (positionMs: number) => invoke("media_seek", { positionMs: Math.round(positionMs) }),
};
