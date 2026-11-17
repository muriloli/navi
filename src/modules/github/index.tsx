import { useEffect, useState } from "react";
import { motion } from "motion/react";
import { ChevronLeft, ChevronRight, GitCommitHorizontal } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import type { IslandModule } from "../types";

interface Month {
  days: number[];
  commits: number;
  prs: number;
  reviews: number;
  issues: number;
}

const GREEN = "34 197 94";
const STALE_MS = 5 * 60_000;
const WEEKDAYS = ["D", "S", "T", "Q", "Q", "S", "S"];
const cache = new Map<string, { at: number; data: Month }>();

const key = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;

function useMonth(month: string) {
  const [data, setData] = useState(cache.get(month)?.data);
  const [error, setError] = useState("");

  useEffect(() => {
    const hit = cache.get(month);
    setData(hit?.data);
    setError("");
    if (hit && Date.now() - hit.at < STALE_MS) return;
    let live = true;
    invoke<Month>("github_month", { month })
      .then((d) => {
        cache.set(month, { at: Date.now(), data: d });
        if (live) setData(d);
      })
      .catch((e) => live && setError(String(e)));
    return () => void (live = false);
  }, [month]);

  return { data, error };
}

function Heatmap({ date, days }: { date: Date; days?: number[] }) {
  const lead = new Date(date.getFullYear(), date.getMonth(), 1).getDay();
  const length = new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate();
  const max = Math.max(1, ...(days ?? []));
  const today = new Date();
  const isThisMonth = key(today) === key(date);

  return (
    <div className="grid grid-cols-7 gap-[5px]">
      {WEEKDAYS.map((d, i) => (
        <span key={i} className="text-center text-[9.5px] font-medium text-white/30">
          {d}
        </span>
      ))}
      {Array.from({ length: lead }, (_, i) => (
        <span key={`lead-${i}`} />
      ))}
      {Array.from({ length }, (_, i) => {
        const count = days?.[i] ?? 0;
        const level = count ? 0.28 + 0.72 * Math.sqrt(count / max) : 0;
        const best = count === max && count > 0;
        return (
          <motion.span
            key={i}
            title={days ? `${i + 1}: ${count} commit${count === 1 ? "" : "s"}` : undefined}
            initial={{ opacity: 0, scale: 0.6 }}
            animate={{ opacity: days ? 1 : [0.35, 0.7, 0.35], scale: 1 }}
            transition={days ? { delay: i * 0.008, type: "spring", stiffness: 500, damping: 30 } : { repeat: Infinity, duration: 1.4 }}
            className="h-[17px] rounded-[5px]"
            style={{
              background: level ? `rgb(${GREEN} / ${level})` : "rgb(255 255 255 / 0.06)",
              boxShadow: [
                best ? `0 0 12px rgb(${GREEN} / 0.55)` : "",
                isThisMonth && i + 1 === today.getDate() ? "inset 0 0 0 1.5px rgb(255 255 255 / 0.7)" : "",
              ]
                .filter(Boolean)
                .join(", ") || undefined,
            }}
          />
        );
      })}
    </div>
  );
}

/** Each axis on a log scale up to a "busy month" target, so 150 commits and 10 PRs read alike. */
const AXES: { label: string; field: keyof Omit<Month, "days">; target: number }[] = [
  { label: "Commits", field: "commits", target: 150 },
  { label: "Code Rev.", field: "reviews", target: 15 },
  { label: "Issues", field: "issues", target: 15 },
  { label: "Pull Req.", field: "prs", target: 15 },
];

function Radar({ data }: { data?: Month }) {
  const size = 176;
  const c = size / 2;
  const r = 58;
  const angle = (i: number) => -Math.PI / 4 + (i * Math.PI) / 2 - Math.PI / 2;
  const at = (i: number, k: number) => [c + Math.cos(angle(i)) * r * k, c + Math.sin(angle(i)) * r * k] as const;
  const values = AXES.map((a) => (data ? Math.min(1, Math.log1p(data[a.field]) / Math.log1p(a.target)) : 0));
  const points = values.map((v, i) => at(i, Math.max(v, 0.06)));

  return (
    <svg viewBox={`0 0 ${size} ${size}`} className="h-full w-full overflow-visible">
      <defs>
        <radialGradient id="gh-glow">
          <stop offset="0" stopColor={`rgb(${GREEN})`} stopOpacity="0.22" />
          <stop offset="1" stopColor={`rgb(${GREEN})`} stopOpacity="0" />
        </radialGradient>
      </defs>
      <circle cx={c} cy={c} r={r + 14} fill="url(#gh-glow)" />
      {[1, 0.66, 0.33].map((k) => (
        <circle key={k} cx={c} cy={c} r={r * k} fill="none" stroke="rgb(255 255 255 / 0.09)" />
      ))}
      {AXES.map((a, i) => {
        const [x, y] = at(i, 1);
        const [lx, ly] = at(i, 1.32);
        return (
          <g key={a.label}>
            <line x1={c} y1={c} x2={x} y2={y} stroke="rgb(255 255 255 / 0.12)" />
            <text x={lx} y={ly - 4} textAnchor="middle" className="fill-white/55 text-[9.5px] font-medium">
              {a.label}
            </text>
            <text x={lx} y={ly + 8} textAnchor="middle" className="fill-white text-[11px] font-semibold tabular-nums">
              {data ? data[a.field] : "–"}
            </text>
          </g>
        );
      })}
      <motion.g
        style={{ originX: `${c}px`, originY: `${c}px` }}
        initial={{ scale: 0, opacity: 0 }}
        animate={{ scale: data ? 1 : 0, opacity: data ? 1 : 0 }}
        transition={{ type: "spring", stiffness: 260, damping: 22, delay: 0.15 }}
      >
        <polygon
          points={points.map((p) => p.join(",")).join(" ")}
          fill={`rgb(${GREEN} / 0.22)`}
          stroke={`rgb(${GREEN})`}
          strokeWidth="1.5"
          strokeLinejoin="round"
        />
        {points.map(([x, y], i) => (
          <circle key={i} cx={x} cy={y} r="3" fill={`rgb(${GREEN})`} stroke="#0b0b0d" strokeWidth="1.5" />
        ))}
      </motion.g>
    </svg>
  );
}

function CommitsTab() {
  const [date, setDate] = useState(() => new Date(new Date().getFullYear(), new Date().getMonth(), 1));
  const { data, error } = useMonth(key(date));
  const best = data ? Math.max(0, ...data.days) : 0;
  const shift = (n: number) => setDate(new Date(date.getFullYear(), date.getMonth() + n, 1));
  const isCurrent = key(date) === key(new Date());

  return (
    <div className="flex h-full gap-4 px-5 pb-4 pt-1">
      <div className="flex w-[300px] shrink-0 flex-col gap-3">
        <div className="flex items-end gap-5">
          <div className="flex items-baseline gap-1.5">
            <span className="text-[30px] font-semibold leading-none tabular-nums">{data?.commits ?? "–"}</span>
            <span className="text-[12px] text-white/45">commits</span>
          </div>
          <div className="flex items-baseline gap-1.5">
            <span className="text-[22px] font-semibold leading-none tabular-nums">{data ? best : "–"}</span>
            <span className="text-[12px] text-white/45">melhor dia</span>
          </div>
          <div className="ml-auto flex items-center gap-0.5 text-white/50">
            <button onClick={() => shift(-1)} aria-label="Mês anterior" className="grid h-6 w-6 place-items-center rounded-full hover:bg-white/10 hover:text-white">
              <ChevronLeft size={14} />
            </button>
            <button
              onClick={() => shift(1)}
              disabled={isCurrent}
              aria-label="Próximo mês"
              className="grid h-6 w-6 place-items-center rounded-full enabled:hover:bg-white/10 enabled:hover:text-white disabled:opacity-30"
            >
              <ChevronRight size={14} />
            </button>
          </div>
        </div>
        <span className="-mt-1.5 text-[11px] capitalize text-white/40">
          {date.toLocaleDateString("pt-BR", { month: "long", year: "numeric" })}
        </span>
        {error ? <span className="text-[12px] text-red-300/80">{error}</span> : <Heatmap key={key(date)} date={date} days={data?.days} />}
      </div>
      <div className="min-w-0 flex-1 p-2">
        <Radar data={data} />
      </div>
    </div>
  );
}

export const githubModule: IslandModule = {
  id: "github",
  label: "Commits",
  icon: GitCommitHorizontal,
  Tab: CommitsTab,
  height: 236,
};
