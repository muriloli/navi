import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Headphones, HeadphoneOff, Mic, MicOff, Users, Volume2, VolumeX } from "lucide-react";
import { createStore } from "../../lib/store";
import { Slider } from "../../lib/ui";
import type { IslandModule } from "../types";

interface Member {
  id: string;
  name: string;
  avatar: string | null;
  /** 0–200, as in Discord's own per-user slider. */
  volume: number;
  /** Muted for this user only. */
  mute: boolean;
  speaking: boolean;
  selfMute: boolean;
  selfDeaf: boolean;
}

/** Mirrors `State` in discord.rs. */
interface DiscordState {
  status: "" | "setup" | "closed" | "login" | "authorizing" | "ready";
  error: string;
  user: string;
  channel: string | null;
  members: Member[];
  mute: boolean;
  deaf: boolean;
}

const store = createStore<DiscordState>({ status: "", error: "", user: "", channel: null, members: [], mute: false, deaf: false });

const SPEAKING = "#30D158";

// Dragging a slider fires faster than Discord answers: per person, send serially and always the latest value.
const pendingVolume = new Map<string, number>();
const sendingVolume = new Set<string>();
async function sendVolume(userId: string, volume: number) {
  pendingVolume.set(userId, volume);
  if (sendingVolume.has(userId)) return;
  sendingVolume.add(userId);
  while (pendingVolume.has(userId)) {
    const next = pendingVolume.get(userId)!;
    pendingVolume.delete(userId);
    await invoke("discord_set_user", { userId, volume: next }).catch(() => {});
    await new Promise((r) => setTimeout(r, 60));
  }
  sendingVolume.delete(userId);
}

function MemberRow({ m }: { m: Member }) {
  // While dragging, the slider follows the hand; Discord's echo catches up afterwards.
  const [dragged, setDragged] = useState<number | null>(null);
  const volume = dragged ?? m.volume;
  return (
    <div className="flex items-center gap-2.5 py-1">
      <div className="relative grid h-7 w-7 shrink-0 place-items-center overflow-hidden rounded-full bg-white/[0.1] text-[12px] font-semibold uppercase">
        {m.avatar ? <img src={m.avatar} alt="" className="h-full w-full object-cover" /> : m.name.slice(0, 1)}
        {/* Inset: the scrolling list clips anything drawn outside the avatar. */}
        <span
          className="absolute inset-0 rounded-full transition-shadow"
          style={{ boxShadow: m.speaking ? `inset 0 0 0 2px ${SPEAKING}` : undefined }}
        />
      </div>
      <div className="flex w-[104px] shrink-0 items-center gap-1 text-[12.5px]">
        <span className={`truncate ${m.mute ? "text-white/40" : ""}`}>{m.name}</span>
        {m.selfDeaf ? (
          <HeadphoneOff size={11} className="shrink-0 text-white/35" />
        ) : (
          m.selfMute && <MicOff size={11} className="shrink-0 text-white/35" />
        )}
      </div>
      <Slider
        value={volume}
        max={200}
        onChange={(v) => {
          setDragged(v);
          sendVolume(m.id, v).then(() => setDragged(null));
        }}
        className={m.mute ? "opacity-40" : ""}
      />
      <span className="w-9 shrink-0 text-right text-[12px] tabular-nums text-white/50">{volume}%</span>
      <button
        onClick={() => invoke("discord_set_user", { userId: m.id, mute: !m.mute })}
        aria-label={m.mute ? `Desmutar ${m.name}` : `Mutar ${m.name}`}
        className={`grid h-7 w-7 shrink-0 place-items-center rounded-full ${m.mute ? "bg-[#FF453A]/20 text-[#FF453A]" : "text-white/60 hover:bg-white/10 hover:text-white"}`}
      >
        {m.mute ? <VolumeX size={15} /> : <Volume2 size={15} />}
      </button>
    </div>
  );
}

function Notice({ children, action }: { children: React.ReactNode; action?: React.ReactNode }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 pb-4 text-center text-[12.5px] text-white/50">
      <div>{children}</div>
      {action}
    </div>
  );
}

function SelfButton({ on, onClick, label, On, Off }: { on: boolean; onClick: () => void; label: string; On: typeof Mic; Off: typeof Mic }) {
  return (
    <button
      onClick={onClick}
      aria-label={label}
      className={`grid h-7 w-7 place-items-center rounded-full ${on ? "bg-[#FF453A]/20 text-[#FF453A]" : "bg-white/[0.06] text-white/70 hover:bg-white/[0.12]"}`}
    >
      {on ? <Off size={15} /> : <On size={15} />}
    </button>
  );
}

function DiscordTab() {
  const s = store.use();

  if (s.status === "setup") return <Notice>Preencha o Client ID e o Client Secret em Configurações → Discord.</Notice>;
  if (s.status === "closed" || s.status === "") return <Notice>{s.error || "Abra o Discord no PC para controlar a call."}</Notice>;
  if (s.status === "authorizing") return <Notice>Autorize a Navi na janela que o Discord abriu.</Notice>;
  if (s.status === "login")
    return (
      <Notice
        action={
          <button onClick={() => invoke("discord_connect")} className="rounded-lg bg-[#5865F2] px-3 py-1.5 text-[12.5px] font-medium text-white">
            Conectar ao Discord
          </button>
        }
      >
        {s.error || "A Navi precisa da sua autorização para ver e controlar a call."}
      </Notice>
    );

  return (
    <div className="flex h-full flex-col px-4 pb-3">
      <div className="flex shrink-0 items-center gap-2 pb-1.5">
        <div className="min-w-0 flex-1 truncate text-[12.5px] text-white/50">{s.channel ?? "Fora de uma call"}</div>
        <SelfButton on={s.mute} onClick={() => invoke("discord_set_self", { mute: !s.mute })} label={s.mute ? "Ligar microfone" : "Mutar microfone"} On={Mic} Off={MicOff} />
        <SelfButton on={s.deaf} onClick={() => invoke("discord_set_self", { deaf: !s.deaf })} label={s.deaf ? "Voltar a ouvir" : "Ensurdecer"} On={Headphones} Off={HeadphoneOff} />
      </div>
      {s.channel === null ? (
        <div className="flex flex-1 items-center justify-center text-[12.5px] text-white/40">Entre em um canal de voz para ver quem está na call.</div>
      ) : s.members.length === 0 ? (
        <div className="flex flex-1 items-center justify-center text-[12.5px] text-white/40">Só você na call por enquanto.</div>
      ) : (
        <div className="-mr-2 flex-1 overflow-y-auto pr-2 [scrollbar-width:none]">
          {s.members.map((m) => (
            <MemberRow key={m.id} m={m} />
          ))}
        </div>
      )}
    </div>
  );
}

export const discordModule: IslandModule = {
  id: "discord",
  label: "Discord",
  icon: Users,
  Tab: DiscordTab,
  height: 208,
  start() {
    invoke<DiscordState>("discord_state").then(store.set);
    listen<DiscordState>("discord://state", ({ payload }) => store.set(payload));
  },
};
