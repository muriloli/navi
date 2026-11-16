import { CalendarDays } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { showActivity } from "../../island/activities";
import { getSettings, isModuleEnabled } from "../../settings/store";

interface Upcoming {
  title: string;
  start: string;
  end: string;
  location: string | null;
  account: string;
}

const POLL_MS = 5 * 60_000;
const LEAD_MS = 10 * 60_000;
let timers: number[] = [];

const clock = (d: Date) => d.toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });

function EventActivity({ e, now }: { e: Upcoming; now: boolean }) {
  const start = new Date(e.start);
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <CalendarDays size={22} strokeWidth={1.75} className="shrink-0 text-sky-400" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13.5px] font-semibold">{e.title}</div>
        <div className="truncate text-[12px] text-white/55">
          {now ? "Começando agora" : "Em 10 min"} · {clock(start)}–{clock(new Date(e.end))}
          {e.location ? ` · ${e.location}` : ""}
        </div>
      </div>
    </div>
  );
}

function schedule(events: Upcoming[]) {
  timers.forEach(clearTimeout);
  timers = [];
  const now = Date.now();
  for (const e of events) {
    const at = new Date(e.start).getTime();
    for (const [when, starting] of [[at - LEAD_MS, false], [at, true]] as const) {
      if (when <= now) continue;
      timers.push(
        window.setTimeout(
          () =>
            showActivity({
              id: `agenda:${e.account}:${e.start}`,
              width: 380,
              height: 64,
              durationMs: starting ? 15_000 : 10_000,
              content: <EventActivity e={e} now={starting} />,
            }),
          when - now,
        ),
      );
    }
  }
}

/** Warns on the island 10 min before and at the start of each Google Calendar event. */
export function watchAgenda() {
  const poll = () => {
    const s = getSettings();
    if (!isModuleEnabled(s, "calendar") || !s.googleAccounts.length) return schedule([]);
    invoke<Upcoming[]>("calendar_upcoming").then(schedule, () => {});
  };
  poll();
  setInterval(poll, POLL_MS);
}
