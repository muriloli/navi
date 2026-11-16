import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check, ListTodo, Plus, X } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../../lib/store";
import type { IslandModule } from "../types";

interface Task {
  id: number;
  title: string;
  note: string;
  color: string;
  done: boolean;
  created: number;
}

/** Same hues as the Memória graph groups, so the island reads as one palette. */
const COLORS = ["", "59,130,246", "139,92,246", "20,184,166", "234,179,8", "244,63,94"];

const store = createStore<Task[]>([]);

function commit(next: Task[]) {
  store.set(next);
  invoke("tasks_save", { tasks: next }).catch(console.error);
}

const update = (id: number, patch: Partial<Task>) => commit(store.get().map((t) => (t.id === id ? { ...t, ...patch } : t)));
const remove = (id: number) => commit(store.get().filter((t) => t.id !== id));
const add = (title: string) => commit([{ id: Date.now(), title, note: "", color: "", done: false, created: Date.now() }, ...store.get()]);

function Card({ t }: { t: Task }) {
  const [editing, setEditing] = useState(false);
  const accent = t.color ? `rgb(${t.color})` : "rgb(255 255 255 / 0.18)";
  const nextColor = COLORS[(COLORS.indexOf(t.color) + 1) % COLORS.length];

  return (
    <motion.div
      layout
      initial={{ opacity: 0, scale: 0.92 }}
      animate={{ opacity: t.done ? 0.45 : 1, scale: 1 }}
      exit={{ opacity: 0, scale: 0.9 }}
      transition={{ type: "spring", stiffness: 420, damping: 32 }}
      className="group relative flex min-h-[88px] flex-col gap-1 overflow-hidden rounded-2xl border border-white/[0.06] bg-white/[0.045] p-3 pl-4"
      style={{ background: t.color && !t.done ? `linear-gradient(160deg, rgb(${t.color} / 0.14), rgb(255 255 255 / 0.03) 70%)` : undefined }}
    >
      <span className="absolute inset-y-3 left-0 w-[3px] rounded-r-full" style={{ background: accent }} />
      <div className="flex items-start gap-2">
        <button
          onClick={() => update(t.id, { done: !t.done })}
          aria-label={t.done ? "Reabrir" : "Concluir"}
          className="mt-[1px] grid h-[18px] w-[18px] shrink-0 place-items-center rounded-full border transition-colors"
          style={{ borderColor: t.done ? accent : "rgb(255 255 255 / 0.3)", background: t.done ? accent : "transparent" }}
        >
          {t.done && <Check size={11} strokeWidth={3} className="text-black/80" />}
        </button>
        {editing ? (
          <input
            autoFocus
            defaultValue={t.title}
            onBlur={(e) => {
              const title = e.target.value.trim();
              if (title && title !== t.title) update(t.id, { title });
              setEditing(false);
            }}
            onKeyDown={(e) => (e.key === "Enter" || e.key === "Escape") && e.currentTarget.blur()}
            className="min-w-0 flex-1 bg-transparent text-[13px] font-semibold leading-snug outline-none"
          />
        ) : (
          <span
            onDoubleClick={() => setEditing(true)}
            className={`min-w-0 flex-1 text-[13px] font-semibold leading-snug ${t.done ? "line-through" : ""}`}
          >
            {t.title}
          </span>
        )}
      </div>
      <textarea
        defaultValue={t.note}
        placeholder="Detalhes…"
        rows={2}
        onBlur={(e) => e.target.value !== t.note && update(t.id, { note: e.target.value })}
        className="ml-[26px] flex-1 resize-none bg-transparent text-[11.5px] leading-snug text-white/55 outline-none placeholder:text-white/20"
      />
      <div className="absolute right-2 top-2 flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
        <button
          onClick={() => update(t.id, { color: nextColor })}
          aria-label="Trocar cor"
          className="h-3.5 w-3.5 rounded-full ring-1 ring-white/30"
          style={{ background: nextColor ? `rgb(${nextColor})` : "transparent" }}
        />
        <button onClick={() => remove(t.id)} aria-label="Apagar" className="grid h-5 w-5 place-items-center rounded-full text-white/40 hover:bg-white/10 hover:text-white">
          <X size={12} />
        </button>
      </div>
    </motion.div>
  );
}

function TasksTab() {
  const tasks = store.use();
  const [draft, setDraft] = useState("");
  const pending = tasks.filter((t) => !t.done).length;
  const sorted = [...tasks.filter((t) => !t.done), ...tasks.filter((t) => t.done)];

  const submit = () => {
    if (draft.trim()) add(draft.trim());
    setDraft("");
  };

  return (
    <div className="flex h-full flex-col gap-3 px-5 pb-4 pt-1">
      <div className="flex items-center gap-3">
        <div className="flex flex-1 items-center gap-2 rounded-full bg-white/[0.06] px-3.5 py-2 ring-1 ring-white/[0.06] focus-within:ring-white/20">
          <Plus size={15} className="text-white/40" />
          <input
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && submit()}
            placeholder="Lembrar de…"
            className="flex-1 bg-transparent text-[13px] outline-none placeholder:text-white/30"
          />
        </div>
        <span className="shrink-0 text-[11.5px] tabular-nums text-white/40">
          {pending ? `${pending} pendente${pending > 1 ? "s" : ""}` : "Tudo em dia"}
        </span>
      </div>
      {tasks.length ? (
        <div className="-mr-2 grid flex-1 auto-rows-min grid-cols-3 gap-2.5 overflow-y-auto pr-2">
          <AnimatePresence initial={false}>
            {sorted.map((t) => (
              <Card key={t.id} t={t} />
            ))}
          </AnimatePresence>
        </div>
      ) : (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 text-white/35">
          <ListTodo size={26} strokeWidth={1.5} />
          <span className="text-[13px]">Anote aqui o que você não pode esquecer</span>
        </div>
      )}
    </div>
  );
}

export const tasksModule: IslandModule = {
  id: "tasks",
  label: "Tarefas",
  icon: ListTodo,
  Tab: TasksTab,
  height: 380,
  start() {
    invoke<Task[]>("tasks_load").then(store.set, console.error);
    listen<Task[]>("tasks://changed", (e) => store.set(e.payload));
  },
};
