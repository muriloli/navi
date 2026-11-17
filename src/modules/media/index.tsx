import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { motion } from "motion/react";
import { Heart, ListMusic, MicVocal, Music, Pause, Play, SkipBack, SkipForward, Speaker } from "lucide-react";
import { useNow } from "../../lib/useNow";
import { showActivity } from "../../island/activities";
import type { IslandModule } from "../types";
import { TrackActivity, Visualizer } from "./parts";
import { CoverFlow, QueueBrowser, useCovers } from "./coverflow";
import { mediaControls, onTrackChange, positionAt, startMedia, useMedia } from "./store";
import { isSpotify, spotifyControls, startSpotify, useSpotify, type LyricLine } from "./spotify";

const formatTime = (ms: number) => {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};

function ControlButton({ onClick, size, children }: { onClick: () => void; size: number; children: React.ReactNode }) {
  return (
    <motion.button
      onClick={onClick}
      className="grid place-items-center rounded-full text-white hover:bg-white/10"
      style={{ width: size, height: size }}
      whileTap={{ scale: 0.86 }}
      transition={{ type: "spring", visualDuration: 0.2, bounce: 0.4 }}
    >
      {children}
    </motion.button>
  );
}

function Progress() {
  const { state, accent } = useMedia();
  const now = useNow(250, !!state?.isPlaying);
  const bar = useRef<HTMLDivElement>(null);
  if (!state?.durationMs) return <div className="h-[18px]" />;

  const position = positionAt(state, now);
  const pct = (position / state.durationMs) * 100;
  const seek = (e: React.MouseEvent) => {
    const r = bar.current!.getBoundingClientRect();
    mediaControls.seek(((e.clientX - r.left) / r.width) * state.durationMs);
  };

  return (
    <div className="flex items-center gap-2.5 text-[11px] tabular-nums text-white/45">
      <span className="w-8 text-right">{formatTime(position)}</span>
      <div ref={bar} onClick={seek} className="group flex h-3 flex-1 items-center">
        <div className="h-[5px] w-full overflow-hidden rounded-full bg-white/15 transition-[height] group-hover:h-[7px]">
          <div
            className="h-full rounded-full"
            style={{
              width: `${pct}%`,
              background: accent ? `rgb(${accent})` : "rgb(var(--fg))",
              transition: "width 0.25s linear, background 0.6s",
            }}
          />
        </div>
      </div>
      <span className="w-8">{formatTime(state.durationMs)}</span>
    </div>
  );
}

function IconButton({ onClick, active, title, children }: { onClick: () => void; active?: boolean; title: string; children: React.ReactNode }) {
  return (
    <motion.button
      onClick={onClick}
      title={title}
      className={`grid h-7 w-7 place-items-center rounded-full hover:bg-white/10 ${active ? "text-white" : "text-white/45"}`}
      whileTap={{ scale: 0.86 }}
    >
      {children}
    </motion.button>
  );
}

function Lyrics({ lines }: { lines: LyricLine[] }) {
  const { state } = useMedia();
  const now = useNow(250, !!state?.isPlaying);
  const timed = lines[0]?.at >= 0;
  const position = state ? positionAt(state, now) : 0;
  const current = timed ? lines.filter((l) => l.at <= position).length - 1 : -1;
  if (!timed) {
    return (
      <div className="h-[62px] overflow-y-auto text-[13px] leading-snug text-white/70 [scrollbar-width:none]">
        {lines.map((l, i) => <div key={i}>{l.text || " "}</div>)}
      </div>
    );
  }
  const line = (i: number) => lines[i]?.text || (i === current ? "♪" : " ");
  return (
    <div className="flex h-[62px] flex-col justify-center leading-snug">
      <div className="truncate text-[12.5px] text-white/35">{line(current - 1)}</div>
      <div className="truncate text-[15px] font-semibold">{line(current)}</div>
      <div className="truncate text-[12.5px] text-white/35">{line(current + 1)}</div>
    </div>
  );
}

interface Device {
  id: string;
  name: string;
  kind: string;
  active: boolean;
}

function Devices({ onClose }: { onClose: () => void }) {
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    invoke<Device[]>("spotify_devices").then(setDevices, (e) => setError(String(e)));
  }, []);
  const pick = (d: Device) => invoke("spotify_transfer", { id: d.id }).then(onClose, (e) => setError(String(e)));
  return (
    <div className="absolute right-4 top-0 z-10 w-56 rounded-2xl bg-[#1c1c1e] p-1.5 shadow-xl ring-1 ring-white/10">
      {error && <div className="px-2.5 py-1.5 text-[12px] text-[#FF6961]">{error}</div>}
      {devices === null && !error && <div className="px-2.5 py-1.5 text-[12px] text-white/45">Procurando…</div>}
      {devices?.length === 0 && <div className="px-2.5 py-1.5 text-[12px] text-white/45">Abra o Spotify em algum dispositivo</div>}
      {devices?.map((d) => (
        <button key={d.id} onClick={() => pick(d)} className="flex w-full items-center gap-2 rounded-xl px-2.5 py-1.5 text-left text-[12.5px] hover:bg-white/10">
          <span className={d.active ? "text-[#1DB954]" : "text-white/30"}>●</span>
          <span className="min-w-0 flex-1 truncate">{d.name}</span>
          <span className="text-[11px] text-white/35">{d.kind}</span>
        </button>
      ))}
    </div>
  );
}

function MediaTab() {
  const { state, accent } = useMedia();
  const { now, lyrics } = useSpotify();
  const { covers, current } = useCovers();
  const [showLyrics, setShowLyrics] = useState(false);
  const [showDevices, setShowDevices] = useState(false);
  const [showQueue, setShowQueue] = useState(false);
  const spotify = isSpotify(state) && !!now;
  if (showQueue) return <QueueBrowser onBack={() => setShowQueue(false)} />;
  if (!state) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 text-white/40">
        <Music size={28} strokeWidth={1.5} />
        <span className="text-[13px]">Nada tocando agora</span>
      </div>
    );
  }

  return (
    <div className="relative flex h-full items-center gap-5 px-5 pb-2">
      <div className="h-[124px] w-[196px] shrink-0">
        <CoverFlow covers={covers} index={current} size={124} sides={1} spread={0.52} glow={accent} onPick={() => setShowQueue(true)} />
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <div className="flex items-start gap-3">
          {showLyrics && lyrics ? (
            <div className="min-w-0 flex-1">
              <Lyrics lines={lyrics} />
            </div>
          ) : (
            <div className="min-w-0 flex-1">
              <div className="truncate text-[17px] font-semibold leading-snug tracking-[-0.01em]">{state.title}</div>
              <div className="truncate text-[14px] text-white/55">{state.artist}</div>
              {spotify && now.next && <div className="truncate text-[11.5px] text-white/35">A seguir: {now.next}</div>}
            </div>
          )}
          <div className="flex items-center gap-0.5">
            <IconButton onClick={() => setShowQueue(true)} title="Fila e histórico">
              <ListMusic size={15} />
            </IconButton>
            {lyrics && (
              <IconButton onClick={() => setShowLyrics(!showLyrics)} active={showLyrics} title="Letra">
                <MicVocal size={15} />
              </IconButton>
            )}
            {spotify && (
              <>
                <IconButton onClick={() => setShowDevices(!showDevices)} active={showDevices} title="Tocar em outro dispositivo">
                  <Speaker size={15} />
                </IconButton>
                <IconButton onClick={spotifyControls.toggleLike} active={now.liked} title={now.liked ? "Descurtir" : "Curtir"}>
                  <Heart size={15} fill={now.liked ? "#1DB954" : "none"} className={now.liked ? "text-[#1DB954]" : undefined} />
                </IconButton>
              </>
            )}
            <div className="pl-1.5">
              <Visualizer height={16} />
            </div>
          </div>
        </div>
        <Progress />
        <div className="flex items-center justify-center gap-4">
          <ControlButton onClick={mediaControls.previous} size={40}>
            <SkipBack size={22} fill="currentColor" strokeWidth={1.5} />
          </ControlButton>
          <ControlButton onClick={mediaControls.playPause} size={48}>
            {state.isPlaying ? (
              <Pause size={30} fill="currentColor" strokeWidth={0} />
            ) : (
              <Play size={28} fill="currentColor" strokeWidth={0} className="translate-x-[2px]" />
            )}
          </ControlButton>
          <ControlButton onClick={mediaControls.next} size={40}>
            <SkipForward size={22} fill="currentColor" strokeWidth={1.5} />
          </ControlButton>
        </div>
      </div>
      {showDevices && spotify && <Devices onClose={() => setShowDevices(false)} />}
    </div>
  );
}

export const mediaModule: IslandModule = {
  id: "media",
  label: "Música",
  icon: Music,
  Tab: MediaTab,
  height: 210,
  start() {
    startMedia();
    startSpotify();
    onTrackChange(() =>
      showActivity({ id: "media:track", width: 360, height: 70, durationMs: 3500, content: <TrackActivity /> }),
    );
  },
};
