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
  z: number;
  vx: number;
  vy: number;
  vz: number;
  born: number;
}

const POLL_MS = 5000;
const RECENT_MS = 24 * 3600_000;
const LABELED_HUBS = 14;

const GROUPS = [
  { key: "Perfil", label: "Perfil", color: [255, 214, 120] },
  { key: "Projetos", label: "Projetos", color: [167, 139, 250] },
  { key: "Stack", label: "Stack", color: [94, 234, 212] },
  { key: "Clientes", label: "Clientes", color: [251, 146, 60] },
  { key: "Diário", label: "Diário", color: [244, 114, 182] },
  { key: "", label: "Suas notas", color: [148, 163, 184] },
] as const;

const groupOf = (n: GraphNode) => {
  if (!n.exists) return null;
  if (!n.memory) return GROUPS[5];
  const sub = n.id.split("/")[2] ?? "";
  return GROUPS.find((g) => g.key && sub.startsWith(g.key)) ?? GROUPS[1];
};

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
    const r = anchor ? 10 : 60;
    const u = Math.random() * 2 - 1;
    const t = Math.random() * Math.PI * 2;
    const s = Math.sqrt(1 - u * u);
    bodies.set(n.id, {
      x: (anchor?.x ?? 0) + s * Math.cos(t) * r,
      y: (anchor?.y ?? 0) + s * Math.sin(t) * r,
      z: (anchor?.z ?? 0) + u * r,
      vx: 0,
      vy: 0,
      vz: 0,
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
      const dy = a.y - b.y;
      const dz = a.z - b.z;
      const d2 = Math.max(dx * dx + dy * dy + dz * dz, 30);
      const f = (260 * alpha) / (d2 * Math.sqrt(d2)) * 10;
      a.vx += dx * f;
      a.vy += dy * f;
      a.vz += dz * f;
      b.vx -= dx * f;
      b.vy -= dy * f;
      b.vz -= dz * f;
    }
  }
  for (const [s, t] of graph.links) {
    const a = bodies.get(s);
    const b = bodies.get(t);
    if (!a || !b) continue;
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const dz = b.z - a.z;
    const d = Math.hypot(dx, dy, dz) || 1;
    const f = ((d - 30) / d) * 0.04 * alpha;
    a.vx += dx * f;
    a.vy += dy * f;
    a.vz += dz * f;
    b.vx -= dx * f;
    b.vy -= dy * f;
    b.vz -= dz * f;
  }
  for (const b of list) {
    b.vx = (b.vx - b.x * 0.01 * alpha) * 0.8;
    b.vy = (b.vy - b.y * 0.01 * alpha) * 0.8;
    b.vz = (b.vz - b.z * 0.01 * alpha) * 0.8;
    b.x += b.vx;
    b.y += b.vy;
    b.z += b.vz;
  }
}

const rgba = (c: readonly number[], a: number) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;

function MemoryTab() {
  const [graph, setGraph] = useState<Graph | null>(null);
  const [error, setError] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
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
    const hubs = new Set(
      [...graph.nodes].sort((a, b) => (degree.get(b.id) ?? 0) - (degree.get(a.id) ?? 0)).slice(0, LABELED_HUBS).map((n) => n.id),
    );
    const radius = (id: string) => 1.6 + Math.sqrt(degree.get(id) ?? 0) * 0.9;
    const groups = new Map(graph.nodes.map((n) => [n.id, groupOf(n)]));

    let alpha = 1;
    let yaw = 0;
    let pitch = -0.35;
    let zoom = 1;
    let fit = 1;
    let hover: string | null = null;
    let drag: { x: number; y: number; moved: boolean } | null = null;
    let idleSince = 0;
    let frame = 0;
    let projected: { n: GraphNode; x: number; y: number; z: number; s: number }[] = [];

    const draw = (now: number) => {
      if (alpha > 0.01) {
        step(graph, alpha);
        alpha *= 0.99;
      }
      if (!drag && now - idleSince > 1500) yaw += 0.0018;

      const w = el.clientWidth;
      const h = el.clientHeight;
      const dpr = devicePixelRatio;
      if (el.width !== w * dpr || el.height !== h * dpr) {
        el.width = w * dpr;
        el.height = h * dpr;
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);

      const all = graph.nodes.map((n) => bodies.get(n.id)!);
      const c = all.reduce((acc, b) => [acc[0] + b.x, acc[1] + b.y, acc[2] + b.z], [0, 0, 0]).map((v) => v / Math.max(all.length, 1));
      const extent = Math.max(20, ...all.map((b) => Math.hypot(b.x - c[0], b.y - c[1], b.z - c[2])));
      fit += ((Math.min(w, h) * 0.46) / extent - fit) * 0.06;
      const camera = extent * 3;
      const [cy, sy, cp, sp] = [Math.cos(yaw), Math.sin(yaw), Math.cos(pitch), Math.sin(pitch)];

      projected = graph.nodes.map((n) => {
        const b = bodies.get(n.id)!;
        const x0 = b.x - c[0];
        const y0 = b.y - c[1];
        const z0 = b.z - c[2];
        const x1 = x0 * cy - z0 * sy;
        const z1 = x0 * sy + z0 * cy;
        const y2 = y0 * cp - z1 * sp;
        const z2 = y0 * sp + z1 * cp;
        const s = (camera / (camera + z2)) * fit * zoom;
        return { n, x: w / 2 + x1 * s, y: h / 2 + y2 * s, z: z2, s };
      });
      const at = new Map(projected.map((p) => [p.n.id, p]));
      const depth = (z: number) => 0.35 + 0.65 * (1 - (z + extent) / (2 * extent));
      const near = new Set(hover ? graph.links.filter((l) => l.includes(hover!)).flat() : []);

      ctx.lineWidth = 0.7;
      for (const [s, t] of graph.links) {
        const a = at.get(s);
        const b = at.get(t);
        if (!a || !b) continue;
        const lit = hover && (s === hover || t === hover);
        const d = depth((a.z + b.z) / 2);
        ctx.strokeStyle = lit ? "rgba(255,255,255,0.75)" : `rgba(190,200,255,${(hover ? 0.05 : 0.16) * d})`;
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        ctx.stroke();
      }

      for (const p of [...projected].sort((a, b) => b.z - a.z)) {
        const { n } = p;
        const g = groups.get(n.id);
        const color = g?.color ?? [120, 120, 130];
        const grow = Math.min(1, Math.max(0, (now - bodies.get(n.id)!.born) / 700));
        const r = radius(n.id) * p.s * (1 - (1 - grow) ** 3);
        if (r <= 0) continue;
        const d = depth(p.z);
        const dim = hover && hover !== n.id && !near.has(n.id) ? 0.15 : 1;
        const a = d * dim;

        const glow = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, r * 3.2);
        glow.addColorStop(0, rgba(color, 0.45 * a));
        glow.addColorStop(1, rgba(color, 0));
        ctx.fillStyle = glow;
        ctx.beginPath();
        ctx.arc(p.x, p.y, r * 3.2, 0, Math.PI * 2);
        ctx.fill();

        const core = ctx.createRadialGradient(p.x - r * 0.35, p.y - r * 0.35, r * 0.1, p.x, p.y, r);
        core.addColorStop(0, rgba([255, 255, 255], a));
        core.addColorStop(0.35, rgba(color, a));
        core.addColorStop(1, rgba(color.map((v) => v * 0.45), a));
        ctx.fillStyle = core;
        ctx.beginPath();
        ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
        ctx.fill();

        if (n.exists && Date.now() - n.modified < RECENT_MS) {
          ctx.strokeStyle = rgba(color, (0.35 + Math.sin(now / 350) * 0.25) * a);
          ctx.lineWidth = 1;
          ctx.beginPath();
          ctx.arc(p.x, p.y, r + 2 + (Math.sin(now / 350) + 1) * 1.5, 0, Math.PI * 2);
          ctx.stroke();
          ctx.lineWidth = 0.7;
        }

        if (hover === n.id || near.has(n.id) || (!hover && hubs.has(n.id) && d > 0.55)) {
          ctx.font = `${hover === n.id ? 600 : 500} ${Math.round(9 + d * 3)}px system-ui`;
          ctx.textAlign = "center";
          ctx.fillStyle = `rgba(255,255,255,${hover === n.id ? 1 : 0.8 * d * dim})`;
          ctx.shadowColor = "rgba(0,0,0,0.9)";
          ctx.shadowBlur = 4;
          ctx.fillText(n.name, p.x, p.y + r + 12);
          ctx.shadowBlur = 0;
        }
      }
      frame = requestAnimationFrame(draw);
    };
    frame = requestAnimationFrame(draw);

    const pick = (e: MouseEvent) => {
      const rect = el.getBoundingClientRect();
      const x = e.clientX - rect.left;
      const y = e.clientY - rect.top;
      let best: GraphNode | null = null;
      let bestZ = Infinity;
      for (const p of projected) {
        if (Math.hypot(p.x - x, p.y - y) < radius(p.n.id) * p.s + 4 && p.z < bestZ) {
          best = p.n;
          bestZ = p.z;
        }
      }
      return best;
    };
    const down = (e: MouseEvent) => {
      drag = { x: e.clientX, y: e.clientY, moved: false };
    };
    const move = (e: MouseEvent) => {
      if (drag && e.buttons) {
        const dx = e.clientX - drag.x;
        const dy = e.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
        yaw += dx * 0.008;
        pitch = Math.max(-1.4, Math.min(1.4, pitch + dy * 0.008));
        drag.x = e.clientX;
        drag.y = e.clientY;
        idleSince = performance.now();
        return;
      }
      const n = pick(e);
      hover = n?.id ?? null;
      setHovered(n);
      el.style.cursor = n?.exists ? "pointer" : "grab";
    };
    const up = (e: MouseEvent) => {
      if (drag && !drag.moved) {
        const n = pick(e);
        if (n?.exists) invoke("memory_open", { id: n.id }).catch((err) => setError(String(err)));
      }
      drag = null;
      idleSince = performance.now();
    };
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      zoom = Math.max(0.5, Math.min(4, zoom * Math.exp(-e.deltaY * 0.0015)));
    };
    const leave = () => {
      hover = null;
      drag = null;
      setHovered(null);
    };
    el.addEventListener("mousedown", down);
    el.addEventListener("mousemove", move);
    el.addEventListener("mouseup", up);
    el.addEventListener("wheel", wheel, { passive: false });
    el.addEventListener("mouseleave", leave);
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener("mousedown", down);
      el.removeEventListener("mousemove", move);
      el.removeEventListener("mouseup", up);
      el.removeEventListener("wheel", wheel);
      el.removeEventListener("mouseleave", leave);
    };
  }, [graph]);

  const notes = graph?.nodes.filter((n) => n.exists) ?? [];
  const memories = notes.filter((n) => n.memory);
  const last = Math.max(0, ...notes.map((n) => n.modified));
  const present = GROUPS.filter((g) => notes.some((n) => groupOf(n) === g));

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
          <b className="font-semibold text-white/80">{memories.length}</b> da IA
        </span>
        {last > 0 && <span className="ml-auto">atualizado {ago(last)}</span>}
      </div>
      <div
        className="relative mt-2 min-h-0 flex-1 overflow-hidden rounded-2xl"
        style={{ background: "radial-gradient(ellipse at 50% 40%, #161629 0%, #0a0a14 55%, #050508 100%)" }}
      >
        <canvas ref={canvas} className="h-full w-full" />
        <div className="pointer-events-none absolute right-3 top-2 flex gap-2.5 text-[10px]" style={{ color: "rgba(255,255,255,0.55)" }}>
          {present.map((g) => (
            <span key={g.label} className="flex items-center gap-1">
              <i className="h-1.5 w-1.5 rounded-full" style={{ background: rgba(g.color, 1) }} />
              {g.label}
            </span>
          ))}
        </div>
        {hovered && (
          <div className="pointer-events-none absolute bottom-2 left-3 text-[11px]" style={{ color: "rgba(255,255,255,0.65)" }}>
            {hovered.exists ? `${hovered.id} · editado ${ago(hovered.modified)}` : `${hovered.name} · ainda não existe`}
          </div>
        )}
        {(error || (graph && !notes.length)) && (
          <div className="absolute inset-0 flex items-center justify-center px-6 text-center text-[12.5px]" style={{ color: "rgba(255,255,255,0.55)" }}>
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
  height: 400,
};
