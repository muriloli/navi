import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Brain } from "lucide-react";
import type { IslandModule } from "../types";

interface GraphNode {
  id: string;
  name: string;
  memory: boolean;
  exists: boolean;
  created: number;
  modified: number;
}
interface Graph {
  vault: string;
  nodes: GraphNode[];
  links: [string, string][];
}
interface Body {
  x: number;
  y: number;
  vx: number;
  vy: number;
  born: number;
}

const POLL_MS = 5000;
const RECENT_MS = 24 * 3600_000;
const MEMORY_COLOR = "#A78BFA";

// Positions survive tab switches, so the graph doesn't re-explode every time it's opened.
const bodies = new Map<string, Body>();

const ago = (ts: number) => {
  const min = Math.floor((Date.now() - ts) / 60_000);
  if (min < 1) return "agora";
  if (min < 60) return `há ${min} min`;
  if (min < 1440) return `há ${Math.floor(min / 60)} h`;
  return `há ${Math.floor(min / 1440)} d`;
};

function place(graph: Graph) {
  const neighbors = new Map<string, string[]>();
  for (const [a, b] of graph.links) {
    neighbors.set(a, [...(neighbors.get(a) ?? []), b]);
    neighbors.set(b, [...(neighbors.get(b) ?? []), a]);
  }
  for (const n of graph.nodes) {
    if (bodies.has(n.id)) continue;
    const anchor = neighbors.get(n.id)?.map((id) => bodies.get(id)).find(Boolean);
    const angle = Math.random() * Math.PI * 2;
    const r = anchor ? 12 : 40 + Math.random() * 40;
    bodies.set(n.id, {
      x: (anchor?.x ?? 0) + Math.cos(angle) * r,
      y: (anchor?.y ?? 0) + Math.sin(angle) * r,
      vx: 0,
      vy: 0,
      born: performance.now(),
    });
  }
  const ids = new Set(graph.nodes.map((n) => n.id));
  for (const id of bodies.keys()) if (!ids.has(id)) bodies.delete(id);
}

// ponytail: O(n²) repulsion, fine for a few hundred notes; switch to Barnes-Hut if vaults get huge.
function step(graph: Graph, alpha: number) {
  const list = graph.nodes.map((n) => bodies.get(n.id)!);
  for (let i = 0; i < list.length; i++) {
    const a = list[i];
    for (let j = i + 1; j < list.length; j++) {
      const b = list[j];
      const dx = a.x - b.x || 0.01;
      const dy = a.y - b.y || 0.01;
      const d2 = Math.max(dx * dx + dy * dy, 25);
      const f = (120 * alpha) / d2;
      a.vx += dx * f;
      a.vy += dy * f;
      b.vx -= dx * f;
      b.vy -= dy * f;
    }
  }
  for (const [s, t] of graph.links) {
    const a = bodies.get(s);
    const b = bodies.get(t);
    if (!a || !b) continue;
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const d = Math.hypot(dx, dy) || 1;
    const f = ((d - 34) / d) * 0.06 * alpha;
    a.vx += dx * f;
    a.vy += dy * f;
    b.vx -= dx * f;
    b.vy -= dy * f;
  }
  for (const b of list) {
    b.vx = (b.vx - b.x * 0.02 * alpha) * 0.82;
    b.vy = (b.vy - b.y * 0.02 * alpha) * 0.82;
    b.x += b.vx;
    b.y += b.vy;
  }
}

function MemoryTab() {
  const [graph, setGraph] = useState<Graph | null>(null);
  const [error, setError] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
  const hover = useRef<string | null>(null);
  const [hovered, setHovered] = useState<GraphNode | null>(null);

  useEffect(() => {
    let alive = true;
    const load = () =>
      invoke<Graph>("memory_graph")
        .then((g) => {
          if (!alive) return;
          setError("");
          setGraph((old) => (old && JSON.stringify(old) === JSON.stringify(g) ? old : g));
        })
        .catch((e) => alive && setError(String(e)));
    load();
    const timer = setInterval(load, POLL_MS);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    const el = canvas.current;
    if (!graph || !el) return;
    place(graph);
    const ctx = el.getContext("2d")!;
    const degree = new Map<string, number>();
    for (const [a, b] of graph.links) {
      degree.set(a, (degree.get(a) ?? 0) + 1);
      degree.set(b, (degree.get(b) ?? 0) + 1);
    }
    const radius = (id: string) => 2.6 + Math.sqrt(degree.get(id) ?? 0) * 1.7;
    let alpha = 1;
    let view = { scale: 1, cx: 0, cy: 0 };
    let frame = 0;

    const toScreen = (b: Body) => ({
      x: el.clientWidth / 2 + (b.x - view.cx) * view.scale,
      y: el.clientHeight / 2 + (b.y - view.cy) * view.scale,
    });

    const draw = (now: number) => {
      if (alpha > 0.02) {
        step(graph, alpha);
        alpha *= 0.985;
      }
      const w = el.clientWidth;
      const h = el.clientHeight;
      const dpr = devicePixelRatio;
      if (el.width !== w * dpr || el.height !== h * dpr) {
        el.width = w * dpr;
        el.height = h * dpr;
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      const rgb = getComputedStyle(el).getPropertyValue("--fg").trim().split(/\s+/).join(",");
      const fg = (a: number) => `rgba(${rgb},${a})`;

      const all = graph.nodes.map((n) => bodies.get(n.id)!);
      if (all.length) {
        const xs = all.map((b) => b.x);
        const ys = all.map((b) => b.y);
        const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
        const target = Math.min(1.6, (w - 120) / Math.max(x1 - x0, 1), (h - 60) / Math.max(y1 - y0, 1));
        view = {
          scale: view.scale + (target - view.scale) * 0.08,
          cx: view.cx + ((x0 + x1) / 2 - view.cx) * 0.08,
          cy: view.cy + ((y0 + y1) / 2 - view.cy) * 0.08,
        };
      }

      const focus = hover.current;
      const near = new Set(focus ? graph.links.filter((l) => l.includes(focus)).flat() : []);
      ctx.lineWidth = 0.8;
      for (const [s, t] of graph.links) {
        const a = bodies.get(s);
        const b = bodies.get(t);
        if (!a || !b) continue;
        const p = toScreen(a);
        const q = toScreen(b);
        ctx.strokeStyle = focus && (s === focus || t === focus) ? "rgba(167,139,250,0.8)" : fg(0.18);
        ctx.beginPath();
        ctx.moveTo(p.x, p.y);
        ctx.lineTo(q.x, q.y);
        ctx.stroke();
      }

      for (const n of graph.nodes) {
        const b = bodies.get(n.id)!;
        const p = toScreen(b);
        const grow = Math.min(1, Math.max(0, (now - b.born) / 600));
        const r = radius(n.id) * (1 - (1 - grow) ** 3);
        const dim = focus && !near.has(n.id) && focus !== n.id;
        ctx.globalAlpha = dim ? 0.25 : 1;
        ctx.fillStyle = !n.exists ? fg(0.3) : n.memory ? MEMORY_COLOR : fg(0.85);
        const recent = n.exists && Date.now() - n.modified < RECENT_MS;
        ctx.shadowColor = n.memory ? MEMORY_COLOR : fg(1);
        ctx.shadowBlur = recent ? 8 + Math.sin(now / 400) * 3 : 0;
        ctx.beginPath();
        ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
        ctx.fill();
        ctx.shadowBlur = 0;
        if (focus === n.id || near.has(n.id) || (degree.get(n.id) ?? 0) >= 4 || graph.nodes.length <= 12) {
          ctx.fillStyle = fg(0.7);
          ctx.font = "10.5px system-ui";
          ctx.textAlign = "center";
          ctx.fillText(n.name, p.x, p.y + r + 11);
        }
      }
      ctx.globalAlpha = 1;
      frame = requestAnimationFrame(draw);
    };
    frame = requestAnimationFrame(draw);

    const at = (e: MouseEvent) => {
      const rect = el.getBoundingClientRect();
      const x = e.clientX - rect.left;
      const y = e.clientY - rect.top;
      return graph.nodes.find((n) => {
        const p = toScreen(bodies.get(n.id)!);
        return Math.hypot(p.x - x, p.y - y) < radius(n.id) + 5;
      });
    };
    const move = (e: MouseEvent) => {
      const n = at(e) ?? null;
      hover.current = n?.id ?? null;
      setHovered(n);
      el.style.cursor = n?.exists ? "pointer" : "default";
    };
    const click = (e: MouseEvent) => {
      const n = at(e);
      if (n?.exists) invoke("memory_open", { id: n.id }).catch((err) => setError(String(err)));
    };
    const leave = () => {
      hover.current = null;
      setHovered(null);
    };
    el.addEventListener("mousemove", move);
    el.addEventListener("click", click);
    el.addEventListener("mouseleave", leave);
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("mousemove", move);
      el.removeEventListener("click", click);
      el.removeEventListener("mouseleave", leave);
    };
  }, [graph]);

  const notes = graph?.nodes.filter((n) => n.exists) ?? [];
  const memories = notes.filter((n) => n.memory);
  const last = Math.max(0, ...notes.map((n) => n.modified));

  return (
    <div className="flex h-full flex-col px-4 pb-3">
      <div className="flex items-center gap-3 text-[11.5px] text-white/45">
        <span>
          <b className="font-semibold text-white/80">{notes.length}</b> notas
        </span>
        <span>
          <b className="font-semibold text-white/80">{graph?.links.length ?? 0}</b> ligações
        </span>
        <span>
          <b className="font-semibold" style={{ color: MEMORY_COLOR }}>
            {memories.length}
          </b>{" "}
          memórias da IA
        </span>
        {last > 0 && <span className="ml-auto">atualizado {ago(last)}</span>}
      </div>
      <div className="relative mt-2 min-h-0 flex-1 overflow-hidden rounded-2xl bg-white/[0.03]">
        <canvas ref={canvas} className="h-full w-full" />
        {hovered && (
          <div className="pointer-events-none absolute bottom-2 left-3 text-[11px] text-white/55">
            {hovered.exists ? `${hovered.id} · editado ${ago(hovered.modified)}` : `${hovered.name} · ainda não existe`}
          </div>
        )}
        {(error || (graph && !notes.length)) && (
          <div className="absolute inset-0 flex items-center justify-center px-6 text-center text-[12.5px] text-white/40">
            {error || "O cofre está vazio. As notas aparecem aqui conforme a IA aprende."}
          </div>
        )}
      </div>
    </div>
  );
}

export const memoryModule: IslandModule = {
  id: "memory",
  label: "Memória",
  icon: Brain,
  Tab: MemoryTab,
  height: 360,
};
