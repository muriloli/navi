import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { BatteryCharging, BatteryMedium, Cpu, Gamepad2, Gauge, MemoryStick, Sun, Volume1, Volume2, VolumeX } from "lucide-react";
import { createStore } from "../../lib/store";
import { Slider } from "../../lib/ui";
import { showActivity } from "../../island/activities";
import { updateSettings, useSettings } from "../../settings/store";
import type { IslandModule } from "../types";

interface Volume {
  level: number;
  isMuted: boolean;
}
interface Stats {
  cpuPercent: number;
  memUsedMb: number;
  memTotalMb: number;
}
interface Battery {
  hasBattery: boolean;
  percent: number;
  isCharging: boolean;
}
/** Mirrors `State` in gamemode.rs. */
interface GameMode {
  active: boolean;
  game: string;
  contained: number;
  freedMb: number;
  closed: number;
  elevated: boolean;
}

const volumeStore = createStore<Volume>({ level: 0, isMuted: false });

const VolumeIcon = ({ v, size }: { v: Volume; size: number }) =>
  v.isMuted || v.level === 0 ? (
    <VolumeX size={size} />
  ) : v.level < 50 ? (
    <Volume1 size={size} />
  ) : (
    <Volume2 size={size} />
  );

function VolumeActivity() {
  const v = volumeStore.use();
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <VolumeIcon v={v} size={17} />
      <div className="h-[5px] flex-1 overflow-hidden rounded-full bg-white/15">
        <div
          className="h-full rounded-full bg-white transition-[width] duration-150"
          style={{ width: `${v.isMuted ? 0 : v.level}%` }}
        />
      </div>
      <span className="w-7 text-right text-[12px] tabular-nums text-white/60">{v.isMuted ? 0 : v.level}</span>
    </div>
  );
}

// DDC/CI writes take ~100 ms each: send serially, always the latest value, dropping the ones in between.
let pendingBrightness: number | null = null;
let sendingBrightness = false;
async function sendBrightness(level: number) {
  pendingBrightness = level;
  if (sendingBrightness) return;
  sendingBrightness = true;
  while (pendingBrightness !== null) {
    const next = pendingBrightness;
    pendingBrightness = null;
    await invoke("set_brightness", { level: next }).catch(() => {});
  }
  sendingBrightness = false;
}

function usePoll<T>(cmd: string, intervalMs: number) {
  const [value, setValue] = useState<T | null>(null);
  useEffect(() => {
    const load = () => invoke<T>(cmd).then(setValue).catch(() => {});
    load();
    const id = setInterval(load, intervalMs);
    return () => clearInterval(id);
  }, [cmd, intervalMs]);
  return value;
}

function Tile({ icon: Icon, label, value, pct, color }: { icon: typeof Cpu; label: string; value: string; pct: number; color: string }) {
  return (
    <div className="flex flex-1 flex-col gap-2 rounded-2xl bg-white/[0.06] p-3">
      <div className="flex items-center gap-1.5 text-[11.5px] text-white/50">
        <Icon size={13} strokeWidth={1.75} />
        {label}
      </div>
      <div className="text-[19px] font-semibold tabular-nums tracking-tight">{value}</div>
      <div className="h-1 overflow-hidden rounded-full bg-white/10">
        <div className="h-full rounded-full transition-[width] duration-700" style={{ width: `${pct}%`, background: color }} />
      </div>
    </div>
  );
}

function GameModeRow({ onConsent }: { onConsent: () => void }) {
  const accepted = useSettings().gameModeAccepted;
  const polled = usePoll<GameMode>("game_mode_state", 3000);
  const [set, setSet] = useState<GameMode | null>(null);
  const [busy, setBusy] = useState(false);
  const mode = set ?? polled;
  const active = !!mode?.active;

  const toggle = async () => {
    if (!active && !accepted) return onConsent();
    setBusy(true);
    setSet(await invoke<GameMode>("game_mode", { on: !active }));
    setBusy(false);
  };
  useEffect(() => setSet(null), [polled]);

  const details = mode && [
    mode.game ? `Jogo: ${mode.game}` : "Abra o jogo",
    `${mode.contained} apps contidos`,
    mode.freedMb > 0 && `${(mode.freedMb / 1024).toFixed(1)} GB liberados`,
    mode.closed > 0 && `${mode.closed} fechados`,
  ].filter(Boolean).join(" · ");

  return (
    <div className={`flex items-center gap-3 rounded-2xl px-3.5 py-2.5 transition-colors ${active ? "bg-[#30D158]/[0.14]" : "bg-white/[0.06]"}`}>
      <Gamepad2 size={17} className={active ? "text-[#30D158]" : "text-white/70"} />
      <div className="min-w-0 flex-1 leading-tight">
        <div className="text-[13px] font-medium">Modo Jogo</div>
        <div className="truncate text-[11.5px] text-white/50">
          {busy ? (active ? "Devolvendo tudo ao normal…" : "Otimizando…") : active ? details : "Tudo para o jogo, o resto em segundo plano"}
        </div>
      </div>
      <button
        onClick={toggle}
        disabled={busy}
        className={`shrink-0 rounded-full px-3.5 py-1 text-[12.5px] font-medium disabled:opacity-50 ${
          active ? "bg-white/[0.1] hover:bg-white/[0.16]" : "bg-[#30D158] text-black hover:bg-[#30D158]/90"
        }`}
      >
        {active ? "Desligar" : "Ativar"}
      </button>
    </div>
  );
}

function GameModeConsent({ onDone }: { onDone: () => void }) {
  const accept = () => {
    updateSettings({ gameModeAccepted: true });
    invoke("game_mode", { on: true });
    onDone();
  };
  return (
    <div className="flex h-full flex-col gap-2.5 px-4 pb-4">
      <div className="flex items-center gap-2 text-[14px] font-semibold">
        <Gamepad2 size={17} className="text-[#30D158]" />
        Antes de ativar o Modo Jogo
      </div>
      <p className="text-[12px] leading-relaxed text-white/65">
        A Navi passa a gerenciar os outros programas enquanto o modo estiver ligado: o app em tela cheia ganha prioridade alta, os demais
        vão para prioridade baixa e modo de eficiência (nos núcleos de economia, quando o processador tiver) e têm a memória liberada. O
        plano de energia vai para Alto desempenho e os apps da sua lista em Configurações recebem um pedido para fechar. Ao desligar, tudo
        volta como estava.
      </p>
      <div className="mt-auto flex justify-end gap-2">
        <button onClick={onDone} className="rounded-full px-3.5 py-1 text-[12.5px] text-white/70 hover:bg-white/10">
          Cancelar
        </button>
        <button onClick={accept} className="rounded-full bg-[#30D158] px-3.5 py-1 text-[12.5px] font-medium text-black hover:bg-[#30D158]/90">
          Concordo e ativar
        </button>
      </div>
    </div>
  );
}

function SystemTab() {
  const [consent, setConsent] = useState(false);
  if (consent) return <GameModeConsent onDone={() => setConsent(false)} />;
  return <SystemPanel onConsent={() => setConsent(true)} />;
}

function SystemPanel({ onConsent }: { onConsent: () => void }) {
  const stats = usePoll<Stats>("get_system_stats", 2000);
  const battery = usePoll<Battery>("get_battery", 30_000);
  const volume = volumeStore.use();
  const [brightness, setBrightness] = useState<number | null>(null);

  useEffect(() => {
    invoke<Volume>("get_volume").then(volumeStore.set);
    invoke<number | null>("get_brightness").then(setBrightness);
  }, []);

  const memPct = stats ? (stats.memUsedMb / stats.memTotalMb) * 100 : 0;

  return (
    <div className="flex h-full flex-col gap-3 px-4 pb-4">
      <div className="flex gap-2.5">
        <Tile icon={Cpu} label="CPU" value={`${Math.round(stats?.cpuPercent ?? 0)}%`} pct={stats?.cpuPercent ?? 0} color="#0A84FF" />
        <Tile
          icon={MemoryStick}
          label="Memória"
          value={stats ? `${(stats.memUsedMb / 1024).toFixed(1)} GB` : "—"}
          pct={memPct}
          color="#BF5AF2"
        />
        {battery?.hasBattery ? (
          <Tile
            icon={battery.isCharging ? BatteryCharging : BatteryMedium}
            label={battery.isCharging ? "Carregando" : "Bateria"}
            value={`${battery.percent}%`}
            pct={battery.percent}
            color={battery.percent <= 20 && !battery.isCharging ? "#FF453A" : "#30D158"}
          />
        ) : (
          <Tile icon={Gauge} label="Memória livre" value={stats ? `${((stats.memTotalMb - stats.memUsedMb) / 1024).toFixed(1)} GB` : "—"} pct={100 - memPct} color="#30D158" />
        )}
      </div>
      <div className="flex flex-col gap-1 rounded-2xl bg-white/[0.06] px-3.5 py-2">
        <div className="flex items-center gap-3">
          <button onClick={() => invoke("toggle_mute")} className="text-white/70 hover:text-white">
            <VolumeIcon v={volume} size={16} />
          </button>
          <Slider value={volume.isMuted ? 0 : volume.level} onChange={(level) => invoke("set_volume", { level })} />
        </div>
        {brightness !== null && (
          <div className="flex items-center gap-3">
            <Sun size={16} className="text-white/70" />
            <Slider
              value={brightness}
              onChange={(level) => {
                setBrightness(level);
                sendBrightness(level);
              }}
            />
          </div>
        )}
      </div>
      <GameModeRow onConsent={onConsent} />
    </div>
  );
}

export const systemModule: IslandModule = {
  id: "system",
  label: "Sistema",
  icon: Gauge,
  Tab: SystemTab,
  height: 236,
  start() {
    invoke<Volume>("get_volume").then(volumeStore.set);
    listen<Volume>("volume://changed", ({ payload }) => {
      volumeStore.set(payload);
      showActivity({ id: "volume", width: 280, height: 40, durationMs: 1600, content: <VolumeActivity /> });
    });
  },
};
