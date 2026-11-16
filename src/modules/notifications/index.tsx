import { AnimatePresence, motion } from "motion/react";
import { Bell, X } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../../lib/store";
import { showActivity } from "../../island/activities";
import type { IslandModule } from "../types";
import { watchAgenda } from "./agenda";
import { watchGmail } from "./gmail";

interface Notification {
  id: number;
  app: string;
  title: string;
  body: string;
  aumid: string | null;
  receivedAt: number;
}

const MAX_KEPT = 30;
const store = createStore<Notification[]>([]);

const timeAgo = (ts: number) => {
  const min = Math.floor((Date.now() - ts) / 60_000);
  if (min < 1) return "agora";
  if (min < 60) return `${min} min`;
  return `${Math.floor(min / 60)} h`;
};

const open = (n: Notification) => n.aumid && invoke("activate_app", { aumid: n.aumid });

function AppBadge({ app }: { app: string }) {
  return (
    <div className="grid h-8 w-8 shrink-0 place-items-center rounded-[10px] bg-white/10 text-[13px] font-semibold">
      {app.slice(0, 1).toUpperCase()}
    </div>
  );
}

function NotificationActivity({ n }: { n: Notification }) {
  return (
    <div className="flex h-full items-center gap-3 px-4" onClick={() => open(n)}>
      <AppBadge app={n.app} />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <span className="truncate text-[13.5px] font-semibold">{n.title}</span>
          <span className="shrink-0 text-[11px] text-white/40">{n.app}</span>
        </div>
        <div className="line-clamp-2 text-[12.5px] leading-snug text-white/60">{n.body}</div>
      </div>
    </div>
  );
}

function NotificationsTab() {
  const list = store.use();
  if (!list.length) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 text-white/40">
        <Bell size={26} strokeWidth={1.5} />
        <span className="text-[13px]">Nenhuma notificação</span>
      </div>
    );
  }
  return (
    <div className="h-full overflow-y-auto px-3 pb-3 [scrollbar-width:none]">
      <AnimatePresence initial={false}>
        {list.map((n) => (
          <motion.div
            key={`${n.id}-${n.receivedAt}`}
            layout
            initial={{ opacity: 0, y: -8 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, x: 40 }}
            onClick={() => open(n)}
            className="group mb-1.5 flex items-start gap-3 rounded-2xl bg-white/[0.06] p-3 hover:bg-white/[0.1]"
          >
            <AppBadge app={n.app} />
            <div className="min-w-0 flex-1">
              <div className="flex items-baseline gap-2">
                <span className="truncate text-[13px] font-semibold">{n.title}</span>
                <span className="ml-auto shrink-0 text-[11px] text-white/35">{timeAgo(n.receivedAt)}</span>
              </div>
              <div className="line-clamp-2 text-[12.5px] leading-snug text-white/55">{n.body}</div>
            </div>
            <button
              onClick={(e) => {
                e.stopPropagation();
                store.set((l) => l.filter((x) => x !== n));
              }}
              className="opacity-0 transition-opacity group-hover:opacity-100"
            >
              <X size={14} className="text-white/50" />
            </button>
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  );
}

export const notificationsModule: IslandModule = {
  id: "notifications",
  label: "Avisos",
  icon: Bell,
  Tab: NotificationsTab,
  height: 250,
  start() {
    watchAgenda();
    watchGmail();
    listen<Omit<Notification, "receivedAt">>("notification://added", ({ payload }) => {
      const n = { ...payload, receivedAt: Date.now() };
      store.set((l) => [n, ...l].slice(0, MAX_KEPT));
      showActivity({
        id: "notification",
        width: 400,
        height: 76,
        durationMs: 4500,
        content: <NotificationActivity n={n} />,
      });
    });
  },
};
