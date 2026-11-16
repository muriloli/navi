import { motion } from "motion/react";
import { invoke } from "@tauri-apps/api/core";
import { Pause, Play, RotateCcw, Timer } from "lucide-react";
import { createStore } from "../../lib/store";
import { useNow } from "../../lib/useNow";
import { showActivity } from "../../island/activities";
import type { IslandModule } from "../types";
import { getSettings } from "../../settings/store";

const TIMER_COLOR = "#FF9F0A";
const PRESETS = [5, 15, 25, 45];

interface TimerState {
  totalMs: number;
  /** Set while running; remaining time is derived from it. */
  endsAt: number | null;
  /** Remaining time while paused. */
  pausedMs: number;
}

const store = createStore<TimerState>({ totalMs: 0, endsAt: null, pausedMs: 0 });
export const useTimer = store.use;
let finishTimeout: ReturnType<typeof setTimeout> | undefined;

export const remainingMs = (t: TimerState, now: number) => (t.endsAt ? Math.max(0, t.endsAt - now) : t.pausedMs);
export const isActive = (t: TimerState) => t.totalMs > 0;

function chime() {
  const ctx = new AudioContext();
  [880, 1320].forEach((freq, i) => {
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    const t = ctx.currentTime + i * 0.18;
    osc.frequency.value = freq;
    gain.gain.setValueAtTime(0.0001, t);
    gain.gain.exponentialRampToValueAtTime(0.25, t + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.9);
    osc.connect(gain).connect(ctx.destination);
    osc.start(t);
    osc.stop(t + 1);
  });
}

function run(ms: number) {
  clearTimeout(finishTimeout);
  store.set((t) => ({ ...t, endsAt: Date.now() + ms, pausedMs: 0 }));
  finishTimeout = setTimeout(() => {
    store.set({ totalMs: 0, endsAt: null, pausedMs: 0 });
    endDnd();
    chime();
    showActivity({ id: "timer:done", width: 300, height: 56, durationMs: 5000, content: <DoneActivity /> });
  }, ms);
}

// Rust only turns DND off if the timer was the one that turned it on.
const endDnd = () => invoke("focus_dnd_end").catch(console.warn);

const timer = {
  start: (minutes: number) => {
    if (getSettings().focusDnd) invoke("focus_dnd_begin").catch(console.warn);
    store.set({ totalMs: minutes * 60_000, endsAt: null, pausedMs: 0 });
    run(minutes * 60_000);
  },
  pause: () => {
    clearTimeout(finishTimeout);
    store.set((t) => ({ ...t, endsAt: null, pausedMs: remainingMs(t, Date.now()) }));
  },
  resume: () => run(store.get().pausedMs),
  reset: () => {
    clearTimeout(finishTimeout);
    store.set({ totalMs: 0, endsAt: null, pausedMs: 0 });
    endDnd();
  },
};

export const formatClock = (ms: number) => {
  const s = Math.ceil(ms / 1000);
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor((s % 3600) / 60)).padStart(h ? 2 : 1, "0");
  return `${h ? `${h}:` : ""}${mm}:${String(s % 60).padStart(2, "0")}`;
};

export function Ring({ progress, size, stroke }: { progress: number; size: number; stroke: number }) {
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  return (
    <svg width={size} height={size} className="-rotate-90">
      <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke={`${TIMER_COLOR}33`} strokeWidth={stroke} />
      <circle
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        stroke={TIMER_COLOR}
        strokeWidth={stroke}
        strokeLinecap="round"
        strokeDasharray={c}
        strokeDashoffset={c * (1 - progress)}
        style={{ transition: "stroke-dashoffset 1s linear" }}
      />
    </svg>
  );
}

/** Ring + countdown for the compact island. */
export function TimerCompact() {
  const t = useTimer();
  const now = useNow(1000, !!t.endsAt);
  const left = remainingMs(t, now);
  return (
    <div className="flex items-center gap-1.5">
      <span className="text-[13px] font-semibold tabular-nums" style={{ color: TIMER_COLOR }}>
        {formatClock(left)}
      </span>
      <Ring progress={left / t.totalMs} size={18} stroke={2.5} />
    </div>
  );
}

function DoneActivity() {
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <div className="grid h-8 w-8 place-items-center rounded-full" style={{ background: `${TIMER_COLOR}26` }}>
        <Timer size={17} color={TIMER_COLOR} strokeWidth={2} />
      </div>
      <span className="text-[14px] font-semibold">Tempo esgotado</span>
    </div>
  );
}

function RoundButton({ onClick, children, tint }: { onClick: () => void; children: React.ReactNode; tint?: string }) {
  return (
    <motion.button
      onClick={onClick}
      whileTap={{ scale: 0.9 }}
      className="grid h-12 w-12 place-items-center rounded-full"
      style={{ background: tint ? `${tint}33` : "rgb(var(--fg) / 0.1)", color: tint ?? "rgb(var(--fg))" }}
    >
      {children}
    </motion.button>
  );
}

function TimerTab() {
  const t = useTimer();
  const now = useNow(1000, !!t.endsAt);

  if (!isActive(t)) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-4">
        <span className="text-[13px] text-white/50">Iniciar foco</span>
        <div className="flex gap-2.5">
          {PRESETS.map((m) => (
            <motion.button
              key={m}
              onClick={() => timer.start(m)}
              whileTap={{ scale: 0.92 }}
              className="h-[60px] w-[76px] rounded-2xl bg-white/[0.08] hover:bg-white/[0.14]"
            >
              <div className="text-[20px] font-semibold tabular-nums">{m}</div>
              <div className="text-[11px] text-white/45">min</div>
            </motion.button>
          ))}
        </div>
      </div>
    );
  }

  const left = remainingMs(t, now);
  return (
    <div className="flex h-full items-center justify-center gap-8">
      <div className="relative grid place-items-center">
        <Ring progress={left / t.totalMs} size={128} stroke={7} />
        <span className="absolute text-[28px] font-semibold tabular-nums tracking-tight">{formatClock(left)}</span>
      </div>
      <div className="flex gap-3">
        <RoundButton onClick={timer.reset}>
          <RotateCcw size={20} />
        </RoundButton>
        <RoundButton onClick={t.endsAt ? timer.pause : timer.resume} tint={TIMER_COLOR}>
          {t.endsAt ? <Pause size={20} fill="currentColor" /> : <Play size={20} fill="currentColor" />}
        </RoundButton>
      </div>
    </div>
  );
}

export const timerModule: IslandModule = {
  id: "timer",
  label: "Foco",
  icon: Timer,
  Tab: TimerTab,
  height: 170,
};
