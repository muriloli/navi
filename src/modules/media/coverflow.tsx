import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "motion/react";
import { ChevronLeft, Music, Play } from "lucide-react";
import { useMedia } from "./store";
import { isSpotify, useSpotify } from "./spotify";

export interface Cover {
  key: string;
  title: string;
  artist: string;
  art: string | null;
  when: "past" | "now" | "next";
}

/** History, the current track and Spotify's queue, keyed by title so a cover keeps its identity as it moves. */
export function useCovers(): { covers: Cover[]; current: number } {
  const { state, art, history } = useMedia();
  const { now } = useSpotify();
  const list: Omit<Cover, "key">[] = [
    ...history.map((h) => ({ ...h, when: "past" as const })),
    ...(state ? [{ title: state.title, artist: state.artist, art, when: "now" as const }] : []),
    ...(now?.queue ?? []).map((q) => ({ title: q.title, artist: q.artist, art: q.image, when: "next" as const })),
  ];
  const seen = new Map<string, number>();
  const covers = list.map((c) => {
    const base = c.title.toLowerCase();
    const n = seen.get(base) ?? 0;
    seen.set(base, n + 1);
    return { ...c, key: `${base}#${n}` };
  });
  return { covers, current: state ? history.length : covers.length };
}

function CoverArt({ art, size }: { art: string | null; size: number }) {
  return art ? (
    <img src={art} alt="" draggable={false} className="h-full w-full object-cover" />
  ) : (
    <div className="grid h-full w-full place-items-center bg-white/10">
      <Music className="text-white/40" size={size * 0.4} strokeWidth={1.5} />
    </div>
  );
}

/**
 * Covers side by side, the selected one facing forward and the rest turned towards it,
 * stacked on each side; changing `index` slides them all.
 */
export function CoverFlow({
  covers,
  index,
  size,
  sides,
  reflect = false,
  spread = 0.72,
  glow,
  onPick,
}: {
  covers: Cover[];
  index: number;
  size: number;
  /** How many covers show on each side. */
  sides: number;
  reflect?: boolean;
  /** Distance from the center to the first side cover, in cover sizes. */
  spread?: number;
  glow?: string | null;
  onPick?: (i: number) => void;
}) {
  return (
    <div className="relative h-full w-full" style={{ perspective: size * 3 }}>
      {covers.map((c, i) => {
        const offset = i - index;
        const d = Math.abs(offset);
        const side = Math.sign(offset);
        return (
          <motion.button
            key={c.key}
            onClick={() => onPick?.(i)}
            tabIndex={-1}
            className="absolute left-1/2 top-0 overflow-hidden"
            style={{
              width: size,
              height: size,
              marginLeft: -size / 2,
              borderRadius: size * 0.16,
              zIndex: 50 - d,
              pointerEvents: d > sides ? "none" : "auto",
              WebkitBoxReflect: reflect ? "below 3px linear-gradient(transparent 62%, rgb(255 255 255 / 0.22))" : undefined,
            }}
            initial={false}
            animate={{
              x: side * (d === 0 ? 0 : size * spread + (d - 1) * size * 0.3),
              z: d === 0 ? 0 : -size * 0.55,
              rotateY: -side * 62,
              opacity: d > sides ? 0 : d === 0 ? 1 : 0.85 - (d - 1) * 0.12,
              boxShadow: d === 0 && glow ? `0 8px 28px rgb(${glow} / 0.35)` : "0 6px 18px rgb(0 0 0 / 0.45)",
            }}
            transition={{ type: "spring", stiffness: 240, damping: 30 }}
          >
            <CoverArt art={c.art} size={size} />
            {d > 0 && <div className="pointer-events-none absolute inset-0 bg-black/25" />}
          </motion.button>
        );
      })}
    </div>
  );
}

const LABEL = { past: "Já tocou", now: "Tocando agora", next: "Na fila" };

/** Browse the history and the queue: wheel or click a side cover to move, click the front one to play it. */
export function QueueBrowser({ onBack }: { onBack: () => void }) {
  const { covers, current } = useCovers();
  const { state, accent } = useMedia();
  const { now } = useSpotify();
  const [index, setIndex] = useState(current);
  const [error, setError] = useState("");
  const wheel = useRef(0);
  useEffect(() => setIndex(current), [current, covers[current]?.key]);

  const go = (i: number) => setIndex(Math.max(0, Math.min(covers.length - 1, i)));
  const playable = (c?: Cover) => !!c && c.when !== "now" && isSpotify(state) && !!now;
  const play = (i: number) => {
    const c = covers[i];
    if (!playable(c)) return;
    setError("");
    const done =
      c.when === "next" ? invoke("spotify_skip", { count: i - current }) : invoke("spotify_play_track", { title: c.title, artist: c.artist });
    done.catch((e) => setError(String(e)));
  };
  const onWheel = (e: React.WheelEvent) => {
    wheel.current += Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (Math.abs(wheel.current) >= 60) {
      go(index + Math.sign(wheel.current));
      wheel.current = 0;
    }
  };
  const selected = covers[index];

  return (
    <div className="relative flex h-full flex-col px-4 pb-3" onWheel={onWheel}>
      <button onClick={onBack} className="absolute left-3 top-0 z-[60] flex items-center gap-0.5 rounded-full px-2 py-1 text-[12px] text-white/55 hover:bg-white/10 hover:text-white">
        <ChevronLeft size={14} />
        Voltar
      </button>
      {covers.length === 0 ? (
        <div className="grid flex-1 place-items-center text-[13px] text-white/40">Nada tocou ainda</div>
      ) : (
        <>
          <div className="h-[112px] shrink-0 pt-1">
            <CoverFlow covers={covers} index={index} size={104} sides={4} reflect glow={index === current ? accent : null} onPick={(i) => (i === index ? play(i) : go(i))} />
          </div>
          <div className="mt-auto text-center leading-tight">
            <div className="truncate text-[14px] font-semibold">{selected?.title}</div>
            <div className="truncate text-[12.5px] text-white/55">{selected?.artist}</div>
            <div className="mt-0.5 flex items-center justify-center gap-2 text-[10.5px] uppercase tracking-wide text-white/30">
              {error ? (
                <span className="normal-case tracking-normal text-[#FF6961]">{error}</span>
              ) : (
                <span>
                  {selected && LABEL[selected.when]} · {index + 1} de {covers.length}
                </span>
              )}
              {playable(selected) && (
                <button onClick={() => play(index)} className="flex items-center gap-1 rounded-full bg-white/10 px-2 py-0.5 text-white/80 hover:bg-white/20">
                  <Play size={9} fill="currentColor" strokeWidth={0} />
                  Tocar
                </button>
              )}
            </div>
          </div>
        </>
      )}
    </div>
  );
}
