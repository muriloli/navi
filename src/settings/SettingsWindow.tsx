import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Keyboard, Palette, Power, Puzzle } from "lucide-react";
import { modules } from "../modules";
import { Segmented, Slider, Toggle } from "../lib/ui";
import { isModuleEnabled, updateSettings, useSettings } from "./store";

const ACCENTS = ["#0A84FF", "#30D158", "#FF9F0A", "#FF375F", "#BF5AF2", "#64D2FF", "#FFD60A"];

function Section({ icon: Icon, title, children }: { icon: typeof Palette; title: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <h2 className="flex items-center gap-2 px-1 text-[12px] font-medium uppercase tracking-wide text-white/45">
        <Icon size={13} strokeWidth={2} />
        {title}
      </h2>
      <div className="divide-y divide-white/[0.06] overflow-hidden rounded-xl border border-white/[0.06] bg-white/[0.045]">
        {children}
      </div>
    </section>
  );
}

function Row({ label, hint, children, disabled }: { label: string; hint?: string; children: React.ReactNode; disabled?: boolean }) {
  return (
    <div className={`flex min-h-[48px] items-center gap-4 px-4 py-2.5 transition-opacity ${disabled ? "pointer-events-none opacity-40" : ""}`}>
      <div className="min-w-0 flex-1">
        <div className="text-[13.5px]">{label}</div>
        {hint && <div className="text-[12px] text-white/45">{hint}</div>}
      </div>
      {children}
    </div>
  );
}

const prettyShortcut = (s: string) =>
  s
    .split("+")
    .map((k) => k.replace(/^Key/, "").replace(/^Digit/, ""))
    .join(" + ");

function ShortcutRecorder({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false);

  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      if (e.key === "Escape") return setRecording(false);
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return;
      const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
      if (!mods.length) return;
      onChange([...mods, e.code].join("+"));
      setRecording(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [recording, onChange]);

  return (
    <button
      onClick={() => setRecording(true)}
      className={`min-w-[150px] rounded-lg px-3 py-1.5 text-[12.5px] transition-colors ${
        recording ? "bg-[#0A84FF] text-white" : "bg-white/[0.08] hover:bg-white/[0.12]"
      }`}
    >
      {recording ? "Pressione as teclas…" : prettyShortcut(value)}
    </button>
  );
}

export function SettingsWindow() {
  const s = useSettings();
  const [autostart, setAutostart] = useState(false);

  useEffect(() => {
    invoke<boolean>("get_autostart").then(setAutostart).catch(() => {});
  }, []);

  return (
    <div className="h-full overflow-y-auto text-white [scrollbar-width:thin]">
      <div className="mx-auto flex max-w-[620px] flex-col gap-6 px-6 py-7">
        <header className="flex items-center gap-3 px-1">
          <div className="h-[22px] w-[52px] rounded-full bg-black shadow-[inset_0_0_0_0.5px_rgba(255,255,255,0.15)]" />
          <div>
            <h1 className="text-[20px] font-semibold tracking-tight">Ilha</h1>
            <p className="text-[12.5px] text-white/50">As mudanças são aplicadas na hora.</p>
          </div>
        </header>

        <Section icon={Palette} title="Aparência">
          <Row label="Posição" hint="Flutuante como no iPhone, ou colada ao topo como o notch do Mac">
            <Segmented
              value={s.position}
              options={[
                { value: "floating", label: "Flutuante" },
                { value: "notch", label: "Notch" },
              ]}
              onChange={(position) => updateSettings({ position })}
            />
          </Row>
          <Row label="Distância do topo" disabled={s.position === "notch"}>
            <div className="flex w-56 items-center gap-3">
              <Slider value={s.offsetY} max={40} onChange={(offsetY) => updateSettings({ offsetY })} />
              <span className="w-9 text-right text-[12px] tabular-nums text-white/50">{s.offsetY}px</span>
            </div>
          </Row>
          <Row label="Tamanho">
            <div className="flex w-56 items-center gap-3">
              <Slider value={s.scale} min={0.8} max={1.3} step={0.05} onChange={(scale) => updateSettings({ scale })} />
              <span className="w-9 text-right text-[12px] tabular-nums text-white/50">{Math.round(s.scale * 100)}%</span>
            </div>
          </Row>
          <Row label="Cor de destaque" hint={s.accentMode === "album" ? "Tirada da capa da música tocando" : undefined}>
            <Segmented
              value={s.accentMode}
              options={[
                { value: "album", label: "Capa do álbum" },
                { value: "fixed", label: "Fixa" },
              ]}
              onChange={(accentMode) => updateSettings({ accentMode })}
            />
          </Row>
          {s.accentMode === "fixed" && (
            <Row label="Cor">
              <div className="flex gap-2">
                {ACCENTS.map((c) => (
                  <button
                    key={c}
                    onClick={() => updateSettings({ accentColor: c })}
                    className="h-6 w-6 rounded-full transition-transform hover:scale-110"
                    style={{ background: c, boxShadow: s.accentColor === c ? `0 0 0 2px #1c1c1e, 0 0 0 4px ${c}` : undefined }}
                  />
                ))}
              </div>
            </Row>
          )}
          <Row label="Intensidade do brilho">
            <div className="flex w-56 items-center gap-3">
              <Slider value={s.glow} max={1} step={0.05} onChange={(glow) => updateSettings({ glow })} />
              <span className="w-9 text-right text-[12px] tabular-nums text-white/50">{Math.round(s.glow * 100)}%</span>
            </div>
          </Row>
          <Row label="Cor automática" hint="Fica branca sobre fundos escuros e volta a ser preta nos claros">
            <Toggle checked={s.adaptiveColor} onChange={(adaptiveColor) => updateSettings({ adaptiveColor })} />
          </Row>
          <Row label="Reduzir movimento" hint="Troca as molas por transições curtas">
            <Toggle checked={s.reducedMotion} onChange={(reducedMotion) => updateSettings({ reducedMotion })} />
          </Row>
        </Section>

        <Section icon={Puzzle} title="Módulos">
          {modules.map((m) => (
            <Row key={m.id} label={m.label}>
              <Toggle
                checked={isModuleEnabled(s, m.id)}
                onChange={(on) => updateSettings({ modules: { ...s.modules, [m.id]: on } })}
              />
            </Row>
          ))}
        </Section>

        <Section icon={Keyboard} title="Atalho">
          <Row label="Abrir e fechar a ilha" hint="Clique e pressione a combinação. Esc cancela.">
            <ShortcutRecorder value={s.shortcut} onChange={(shortcut) => updateSettings({ shortcut })} />
          </Row>
        </Section>

        <Section icon={Power} title="Sistema">
          <Row label="Iniciar com o Windows">
            <Toggle
              checked={autostart}
              onChange={(on) => invoke("set_autostart", { enabled: on }).then(() => setAutostart(on))}
            />
          </Row>
        </Section>
      </div>
    </div>
  );
}
