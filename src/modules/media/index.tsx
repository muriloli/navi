import { useRef } from "react";
import { motion } from "motion/react";
import { Music, Pause, Play, SkipBack, SkipForward } from "lucide-react";
import { useNow } from "../../lib/useNow";
import { showActivity } from "../../island/activities";
import type { IslandModule } from "../types";
import { Artwork, TrackActivity, Visualizer } from "./parts";
import { mediaControls, onTrackChange, positionAt, startMedia, useMedia } from "./store";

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

function MediaTab() {
  const { state } = useMedia();
  if (!state) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 text-white/40">
        <Music size={28} strokeWidth={1.5} />
        <span className="text-[13px]">Nada tocando agora</span>
      </div>
    );
  }

  return (
    <div className="flex h-full items-center gap-5 px-6 pb-2">
      <Artwork size={124} radius={20} shadow />
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <div className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <div className="truncate text-[17px] font-semibold leading-snug tracking-[-0.01em]">{state.title}</div>
            <div className="truncate text-[14px] text-white/55">{state.artist}</div>
          </div>
          <div className="pt-1.5">
            <Visualizer height={16} />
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
    onTrackChange(() =>
      showActivity({ id: "media:track", width: 360, height: 70, durationMs: 3500, content: <TrackActivity /> }),
    );
  },
};
