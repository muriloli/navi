import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Contrast, Monitor, Plus, Sun, Trash2 } from "lucide-react";
import { createStore } from "../../lib/store";
import { Slider } from "../../lib/ui";
import { updateSettings, useSettings, type DisplayProfile } from "../../settings/store";
import type { IslandModule } from "../types";

/** What display.rs has on the screen: the profile in effect and, when a `displayByApp` rule picked it, the app. */
interface Active {
  profile: string;
  app: string | null;
}

const MAX_PROFILES = 5;

const activeStore = createStore<Active>({ profile: "", app: null });

function Chip({ selected, onClick, children }: { selected: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      onClick={onClick}
      className={`flex h-7 shrink-0 items-center rounded-full px-3 text-[12.5px] font-medium transition-colors ${
        selected ? "bg-white/[0.18]" : "bg-white/[0.06] text-white/60 hover:bg-white/[0.1]"
      }`}
    >
      {children}
    </button>
  );
}

function DisplayTab() {
  const s = useSettings();
  const active = activeStore.use();
  const [error, setError] = useState("");
  const profiles = s.displayProfiles;
  const profile = profiles.find((p) => p.id === s.displayProfile);
  const auto = active.app ? profiles.find((p) => p.id === active.profile) : undefined;

  const select = (id: string) => {
    setError("");
    updateSettings({ displayProfile: id });
  };

  const edit = (patch: Partial<DisplayProfile>) => {
    if (!profile) return;
    const next = { ...profile, ...patch };
    updateSettings({ displayProfiles: profiles.map((p) => (p.id === next.id ? next : p)) });
    // While an app's rule shows another profile, this one is not on screen: nothing to preview.
    if (auto && auto.id !== next.id) return;
    invoke("display_preview", { gamma: next.gamma, contrast: next.contrast }).then(
      () => setError(""),
      (e) => setError(String(e)),
    );
  };

  const add = () => {
    const id = `p${Date.now().toString(36)}`;
    updateSettings({
      displayProfiles: [...profiles, { id, name: `Perfil ${profiles.length + 1}`, gamma: 1.2, contrast: 1 }],
      displayProfile: id,
    });
  };

  const remove = () => {
    if (!profile) return;
    updateSettings({
      displayProfiles: profiles.filter((p) => p.id !== profile.id),
      displayProfile: "",
      displayByApp: Object.fromEntries(Object.entries(s.displayByApp).filter(([, id]) => id !== profile.id)),
    });
  };

  return (
    <div className="flex h-full flex-col gap-2.5 px-4 pb-4">
      <div className="flex items-center gap-1.5 overflow-hidden">
        <Chip selected={!profile} onClick={() => select("")}>
          Original
        </Chip>
        {profiles.map((p) => (
          <Chip key={p.id} selected={p.id === profile?.id} onClick={() => select(p.id)}>
            <span className="max-w-[96px] truncate">{p.name}</span>
          </Chip>
        ))}
        {profiles.length < MAX_PROFILES && (
          <button
            onClick={add}
            aria-label="Novo perfil"
            className="grid h-7 w-7 shrink-0 place-items-center rounded-full bg-white/[0.06] text-white/60 hover:bg-white/[0.1] hover:text-white"
          >
            <Plus size={14} />
          </button>
        )}
      </div>

      {profile ? (
        <div className="flex flex-col gap-1 rounded-2xl bg-white/[0.06] px-3.5 py-2">
          <div className="flex items-center gap-2">
            <input
              value={profile.name}
              onChange={(e) => edit({ name: e.target.value })}
              maxLength={20}
              aria-label="Nome do perfil"
              className="min-w-0 flex-1 bg-transparent text-[12.5px] font-medium outline-none placeholder:text-white/30"
              placeholder="Nome do perfil"
            />
            <button onClick={remove} aria-label="Apagar perfil" className="text-white/40 hover:text-[#FF453A]">
              <Trash2 size={14} />
            </button>
          </div>
          <div className="flex items-center gap-3">
            <Sun size={16} className="shrink-0 text-white/70" />
            <Slider value={profile.gamma} min={0.5} max={2} step={0.05} onChange={(gamma) => edit({ gamma })} />
            <span className="w-9 shrink-0 text-right text-[12px] tabular-nums text-white/50">{Math.round(profile.gamma * 100)}%</span>
          </div>
          <div className="flex items-center gap-3">
            <Contrast size={16} className="shrink-0 text-white/70" />
            <Slider value={profile.contrast} min={0.5} max={1.5} step={0.05} onChange={(contrast) => edit({ contrast })} />
            <span className="w-9 shrink-0 text-right text-[12px] tabular-nums text-white/50">{Math.round(profile.contrast * 100)}%</span>
          </div>
        </div>
      ) : (
        <div className="flex flex-1 items-center rounded-2xl bg-white/[0.06] px-3.5 text-[12.5px] text-white/50">
          Imagem original do monitor. Escolha um perfil ou crie um no +.
        </div>
      )}

      {error ? (
        <div className="truncate text-[11.5px] text-[#FF453A]">{error}</div>
      ) : (
        auto && (
          <div className="truncate text-[11.5px] text-white/45">
            Automático: {auto.name} enquanto {active.app} está em foco
          </div>
        )
      )}
    </div>
  );
}

export const displayModule: IslandModule = {
  id: "display",
  label: "Tela",
  icon: Monitor,
  Tab: DisplayTab,
  height: 176,
  start() {
    invoke<Active>("display_active").then(activeStore.set);
    listen<Active>("display://active", ({ payload }) => activeStore.set(payload));
  },
};
