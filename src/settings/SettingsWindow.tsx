import { useEffect, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { motion } from "motion/react";
import { listen } from "@tauri-apps/api/event";
import { CalendarDays, EyeOff, Headphones, Keyboard, MessageCircle, Music, Palette, PanelBottom, Puzzle, Sparkles, Wrench, type LucideIcon } from "lucide-react";
import { modules } from "../modules";
import { Segmented, Slider, Toggle } from "../lib/ui";
import { isModuleEnabled, updateSettings, useSettings } from "./store";

const ACCENTS = ["#0A84FF", "#30D158", "#FF9F0A", "#FF375F", "#BF5AF2", "#64D2FF", "#FFD60A"];

function Section({ title, children }: { title?: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      {title && <h2 className="px-1 text-[12px] font-medium uppercase tracking-wide text-white/45">{title}</h2>}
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


const inputClass =
  "rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] outline-none ring-1 ring-inset ring-white/[0.06] placeholder:text-white/30 focus:ring-white/25";

function SecretField({ name, label, placeholder, hint, onChange }: {
  name: string;
  label: string;
  placeholder: string;
  hint: string;
  onChange?: (saved: boolean) => void;
}) {
  const [saved, setSavedState] = useState<boolean | null>(null);
  const setSaved = (value: boolean) => {
    setSavedState(value);
    onChange?.(value);
  };
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<boolean>("has_secret", { name }).then(setSaved);
  }, [name]);

  const save = () =>
    invoke("set_secret", { name, value: draft })
      .then(() => {
        setSaved(true);
        setDraft("");
        setError("");
      })
      .catch((e) => setError(String(e)));
  const remove = () => invoke("delete_secret", { name }).then(() => setSaved(false));

  return (
    <Row
      label={label}
      hint={error || (saved ? "Guardada no Gerenciador de Credenciais do Windows" : hint)}
    >
      {saved ? (
        <button onClick={remove} className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]">
          Remover
        </button>
      ) : (
        <div className="flex gap-2">
          <input
            type="password"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && draft.trim() && save()}
            placeholder={placeholder}
            className={`w-48 ${inputClass}`}
          />
          <button
            onClick={save}
            disabled={!draft.trim()}
            className="rounded-lg bg-[#0A84FF] px-3 py-1.5 text-[12.5px] font-medium disabled:opacity-40"
          >
            Salvar
          </button>
        </div>
      )}
    </Row>
  );
}

interface Cost {
  since: string;
  total_usd: number;
  by_model: [string, number][];
  refreshed_at: string | null;
}

const usd = (v: number) => v.toLocaleString("pt-BR", { style: "currency", currency: "USD" });

function ApiCost() {
  const [hasKey, setHasKey] = useState(false);
  const [cost, setCost] = useState<Cost | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const load = () => {
    setLoading(true);
    setError("");
    invoke<Cost>("api_cost")
      .then(setCost)
      .catch((e) => setError(String(e)))
      .finally(() => setLoading(false));
  };
  useEffect(() => {
    if (hasKey) load();
    else setCost(null);
  }, [hasKey]);

  const models = cost?.by_model
    .filter(([, v]) => v >= 0.01)
    .map(([m, v]) => `${m.replace("claude-", "")} ${usd(v)}`)
    .join(" · ");
  const refreshed = cost?.refreshed_at && new Date(cost.refreshed_at).toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" });

  return (
    <>
      <SecretField
        name="anthropic_admin_key"
        label="Chave de Admin (custo)"
        placeholder="sk-ant-admin…"
        hint="Admin API key do Console, só para ler o gasto oficial da organização"
        onChange={setHasKey}
      />
      {hasKey && (
        <Row
          label="Gasto este mês"
          hint={error || [models, refreshed && `dados até ${refreshed} (a Anthropic atualiza em até 24 h)`].filter(Boolean).join(" — ")}
        >
          <button
            onClick={load}
            disabled={loading}
            className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] tabular-nums hover:bg-white/[0.12] disabled:opacity-60"
          >
            {loading ? "…" : cost ? usd(cost.total_usd) : "Atualizar"}
          </button>
        </Row>
      )}
    </>
  );
}

const TOOL_MODULES = [
  { id: "memory", label: "Memória (Obsidian)" },
  { id: "pc", label: "Controle do PC", hint: "Apps, janelas, volume; PowerShell e arquivos pedem confirmação" },
  { id: "claudeCode", label: "Claude Code", hint: "Listar sessões e enviar prompts para elas" },
  { id: "calendar", label: "Google Agenda", hint: "Ler eventos; criar evento pede confirmação" },
  { id: "whatsapp", label: "WhatsApp", hint: "Ler as conversas do dia para resumos e apontamentos (só leitura)" },
  { id: "worklog", label: "Apontamentos", hint: "Levanta sessões do Claude Code e commits do dia para montar os apontamentos" },
  { id: "gmail", label: "Gmail", hint: "Ler e resumir e-mails e avisar quando chegar um novo (só leitura)" },
  { id: "rgb", label: "Luzes RGB", hint: "Cor, efeito e brilho da RAM e do teclado via OpenRGB (servidor SDK ligado)" },
  { id: "spotify", label: "Spotify", hint: "Tocar, enfileirar, curtir e montar filas; criar playlist pede confirmação" },
  { id: "displayControl", label: "Perfis de tela", hint: "Trocar o perfil da aba Tela e ajustar brilho e contraste" },
  { id: "discordControl", label: "Discord", hint: "Ver a call, mutar e mudar o volume de alguém, mutar o seu microfone" },
  { id: "mcp", label: "Servidores MCP", hint: "Toda chamada pede confirmação" },
];

const MAX_GOOGLE_ACCOUNTS = 2;

function WhatsApp() {
  const s = useSettings();
  const [qr, setQr] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const pair = () => {
    setBusy(true);
    setError("");
    const onQr = new Channel<string>();
    onQr.onmessage = setQr;
    invoke("whatsapp_pair", { onQr })
      .then(() => updateSettings({ whatsappLinked: true }))
      .catch((e) => setError(String(e)))
      .finally(() => {
        setBusy(false);
        setQr("");
      });
  };

  if (s.whatsappLinked) {
    return (
      <Row label="Conta conectada" hint="Só leitura. Para trocar, remova o aparelho em WhatsApp → Aparelhos conectados e conecte de novo">
        <button onClick={() => updateSettings({ whatsappLinked: false })} className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]">
          Conectar de novo
        </button>
      </Row>
    );
  }
  return (
    <>
      <Row
        label="Conectar WhatsApp"
        hint={error || (qr ? "No celular: WhatsApp → Aparelhos conectados → Conectar aparelho, e aponte para o QR" : "Abre o WhatsApp Web escondido e mostra o QR aqui; leva uns 20 s")}
      >
        <button onClick={pair} disabled={busy} className="rounded-lg bg-[#0A84FF] px-3 py-1.5 text-[12.5px] font-medium disabled:opacity-40">
          {busy ? (qr ? "Aguardando leitura…" : "Gerando QR…") : "Mostrar QR"}
        </button>
      </Row>
      {qr && (
        <div className="flex justify-center py-3">
          <img src={qr} alt="QR do WhatsApp" className="h-56 w-56 rounded-xl bg-white p-2" />
        </div>
      )}
    </>
  );
}

function GoogleCalendar() {
  const s = useSettings();
  const [clientId, setClientId] = useState(s.googleClientId);
  const [hasSecret, setHasSecret] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const ready = !!s.googleClientId && hasSecret;

  const connect = () => {
    setBusy(true);
    setError("");
    invoke<string>("google_connect")
      .then((email) => updateSettings({ googleAccounts: [...s.googleAccounts.filter((a) => a !== email), email] }))
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(false));
  };
  const disconnect = (email: string) =>
    invoke("google_disconnect", { email }).then(() => updateSettings({ googleAccounts: s.googleAccounts.filter((a) => a !== email) }));

  return (
    <>
      <Row
        label="Client ID"
        hint="console.cloud.google.com → novo projeto → ative a Google Calendar API e a Gmail API → Tela de consentimento (Externo, adicione seus e-mails como testadores) → Credenciais → ID do cliente OAuth do tipo App para computador"
      >
        <input
          value={clientId}
          onChange={(e) => setClientId(e.target.value)}
          onBlur={() => clientId.trim() !== s.googleClientId && updateSettings({ googleClientId: clientId.trim() })}
          placeholder="…apps.googleusercontent.com"
          className={`w-56 ${inputClass}`}
        />
      </Row>
      <SecretField
        name="google_client_secret"
        label="Client secret"
        placeholder="GOCSPX-…"
        hint="Do mesmo ID do cliente OAuth"
        onChange={setHasSecret}
      />
      {s.googleAccounts.map((email) => (
        <Row key={email} label={email} hint="Conectada">
          <button onClick={() => disconnect(email)} className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]">
            Remover
          </button>
        </Row>
      ))}
      {s.googleAccounts.length < MAX_GOOGLE_ACCOUNTS && (
        <Row
          label={s.googleAccounts.length ? "Conectar outra conta" : "Conectar conta"}
          hint={error || (ready ? "Abre o login do Google no navegador" : "Preencha o Client ID e o Client secret primeiro")}
        >
          <button
            onClick={connect}
            disabled={!ready || busy}
            className="rounded-lg bg-[#0A84FF] px-3 py-1.5 text-[12.5px] font-medium disabled:opacity-40"
          >
            {busy ? "Aguardando login…" : "Conectar"}
          </button>
        </Row>
      )}
      {s.gmailMuted.map((sender) => (
        <Row key={sender} label={sender} hint="Silenciado: não avisa na ilha">
          <button
            onClick={() => updateSettings({ gmailMuted: s.gmailMuted.filter((m) => m !== sender) })}
            className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]"
          >
            Reativar
          </button>
        </Row>
      ))}
    </>
  );
}

/** Discord voice controls: the user's own Discord application, since RPC is closed to unapproved apps. */
interface DiscordAccounts {
  status: string;
  userId: string;
  accounts: { id: string; name: string }[];
}

function Discord() {
  const s = useSettings();
  const [clientId, setClientId] = useState(s.discordClientId);
  const [d, setD] = useState<DiscordAccounts>({ status: "", userId: "", accounts: [] });

  useEffect(() => {
    invoke<DiscordAccounts>("discord_state").then(setD);
    const off = listen<DiscordAccounts>("discord://state", ({ payload }) => setD(payload));
    return () => void off.then((f) => f());
  }, []);
  const { status } = d;

  return (
    <>
      <Row
        label="Client ID"
        hint="discord.com/developers/applications → New Application → OAuth2 → copie o Client ID; em Redirects, clique em Add Redirect, escreva http://localhost e clique em Save Changes"
      >
        <input
          value={clientId}
          onChange={(e) => setClientId(e.target.value)}
          onBlur={() => clientId.trim() !== s.discordClientId && updateSettings({ discordClientId: clientId.trim() })}
          placeholder="número de 18 ou 19 dígitos"
          className={`w-56 ${inputClass}`}
        />
      </Row>
      <SecretField name="discord_client_secret" label="Client Secret" placeholder="Reset Secret → copiar" hint="Na mesma página OAuth2 do aplicativo" />
      {d.accounts.map((a) => {
        const active = status === "ready" && a.id === d.userId;
        return (
          <Row key={a.id} label={a.name || a.id} hint={active ? "Em uso agora. A call aparece na aba Discord da ilha." : "Salva: entra sozinha quando você usar esta conta no Discord"}>
            <button
              onClick={() => invoke("discord_remove_account", { id: a.id })}
              className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]"
            >
              Remover
            </button>
          </Row>
        );
      })}
      {status !== "ready" && (
        <Row
          label={d.accounts.length ? "Adicionar conta" : "Conectar conta"}
          hint={
            status === "setup"
              ? "Preencha o Client ID e o Client Secret primeiro (pode levar alguns segundos para reconhecer)"
              : status === "closed"
                ? "Abra o Discord no PC"
                : status === "authorizing"
                  ? "Autorize na janela que o Discord abriu"
                  : "O Discord abre uma janela pedindo sua autorização"
          }
        >
          <button
            onClick={() => invoke("discord_connect")}
            disabled={status !== "login"}
            className="rounded-lg bg-[#5865F2] px-3 py-1.5 text-[12.5px] font-medium text-white disabled:opacity-40"
          >
            Conectar
          </button>
        </Row>
      )}
      {status === "ready" && (
        <Row
          label="Adicionar outra conta"
          hint="No app do Discord, troque de conta (clique no seu avatar → Trocar de conta); a Navi pede para conectar a nova conta, e as já salvas entram sozinhas"
          children={null}
        />
      )}
    </>
  );
}

function Spotify() {
  const s = useSettings();
  const [clientId, setClientId] = useState(s.spotifyClientId);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const connect = () => {
    setBusy(true);
    setError("");
    invoke<string>("spotify_connect")
      .then((spotifyUser) => updateSettings({ spotifyUser }))
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(false));
  };
  const disconnect = () => invoke("spotify_disconnect").then(() => updateSettings({ spotifyUser: "" }));

  return (
    <>
      <Row
        label="Client ID"
        hint="developer.spotify.com/dashboard → Create app → Redirect URI http://127.0.0.1:8888/callback → Web API. Sem client secret."
      >
        <input
          value={clientId}
          onChange={(e) => setClientId(e.target.value)}
          onBlur={() => clientId.trim() !== s.spotifyClientId && updateSettings({ spotifyClientId: clientId.trim() })}
          placeholder="32 caracteres"
          className={`w-56 ${inputClass}`}
        />
      </Row>
      {s.spotifyUser ? (
        <Row label={s.spotifyUser} hint="Conectado. Curtir e trocar de dispositivo aparecem na aba Música.">
          <button onClick={disconnect} className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]">
            Remover
          </button>
        </Row>
      ) : (
        <Row label="Conectar conta" hint={error || (s.spotifyClientId ? "Abre o login do Spotify no navegador" : "Preencha o Client ID primeiro")}>
          <button
            onClick={connect}
            disabled={!s.spotifyClientId || busy}
            className="rounded-lg bg-[#1DB954] px-3 py-1.5 text-[12.5px] font-medium text-black disabled:opacity-40"
          >
            {busy ? "Aguardando login…" : "Conectar"}
          </button>
        </Row>
      )}
      <SecretField
        name="lastfm_api_key"
        label="Chave da API do Last.fm"
        placeholder="32 caracteres"
        hint="Grátis em last.fm/api/account/create; usada para achar artistas parecidos"
      />
      <Row label="Música por app" hint="Ao abrir o app sem nada tocando, sugere a playlist na ilha: app → nome da sua playlist ou URI. Vazio desliga." children={null} />
      <JsonField
        value={s.musicByApp}
        onChange={(musicByApp) => updateSettings({ musicByApp })}
        placeholder={`{
  "Code": "rises the moon",
  "ForzaHorizon5": "Forza6Horizons"
}`}
      />
    </>
  );
}

function AppList({ field, hint }: { field: "hideInApps" | "gameModeClose"; hint: string }) {
  const s = useSettings();
  const apps = s[field];
  const [draft, setDraft] = useState("");
  const add = () => {
    const app = draft.trim().replace(/\.exe$/i, "");
    if (app && !apps.some((a) => a.toLowerCase() === app.toLowerCase())) updateSettings({ [field]: [...apps, app] });
    setDraft("");
  };

  return (
    <>
      <Row label="Adicionar app" hint="Nome do processo, como aparece no Gerenciador de Tarefas → Detalhes (ex.: Code, chrome, Teams)">
        <input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          onBlur={add}
          placeholder="Code"
          className={`w-56 ${inputClass}`}
        />
      </Row>
      {apps.map((app) => (
        <Row key={app} label={app} hint={hint}>
          <button
            onClick={() => updateSettings({ [field]: apps.filter((a) => a !== app) })}
            className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]"
          >
            Remover
          </button>
        </Row>
      ))}
    </>
  );
}

/** Setting `displayByApp`: the display profile applied while an app is focused. */
function DisplayByApp() {
  const s = useSettings();
  const [draft, setDraft] = useState("");
  const [profile, setProfile] = useState("");
  const profiles = s.displayProfiles;
  const chosen = profiles.some((p) => p.id === profile) ? profile : (profiles[0]?.id ?? "");
  const add = () => {
    const app = draft.trim().replace(/.exe$/i, "");
    if (!app || !chosen) return;
    const others = Object.fromEntries(Object.entries(s.displayByApp).filter(([a]) => a.toLowerCase() !== app.toLowerCase()));
    updateSettings({ displayByApp: { ...others, [app]: chosen } });
    setDraft("");
  };

  if (!profiles.length) return <Row label="Nenhum perfil" hint="Crie um perfil na aba Tela da ilha para ligá-lo a um app">{null}</Row>;
  return (
    <>
      <Row label="Adicionar app" hint="Nome do processo, como aparece no Gerenciador de Tarefas → Detalhes. O perfil vale enquanto o app estiver em foco">
        <div className="flex items-center gap-2">
          <input
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && add()}
            placeholder="nome-do-jogo"
            className={`w-36 ${inputClass}`}
          />
          <select value={chosen} onChange={(e) => setProfile(e.target.value)} className={inputClass}>
            {profiles.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <button onClick={add} className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]">
            Adicionar
          </button>
        </div>
      </Row>
      {Object.entries(s.displayByApp).map(([app, id]) => (
        <Row key={app} label={app} hint={`Perfil: ${profiles.find((p) => p.id === id)?.name ?? "apagado"}`}>
          <button
            onClick={() => updateSettings({ displayByApp: Object.fromEntries(Object.entries(s.displayByApp).filter(([a]) => a !== app)) })}
            className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]"
          >
            Remover
          </button>
        </Row>
      ))}
    </>
  );
}

/** Edits an object setting as JSON; saves only when it parses. */
function JsonField({ value, onChange, placeholder }: { value: object; onChange: (v: Record<string, never>) => void; placeholder: string }) {
  const [text, setText] = useState(() => (Object.keys(value).length ? JSON.stringify(value, null, 2) : ""));
  const [error, setError] = useState("");
  const commit = () => {
    try {
      const parsed = text.trim() ? JSON.parse(text) : {};
      if (typeof parsed !== "object" || Array.isArray(parsed) || parsed === null) throw new Error("Precisa ser um objeto { }");
      setError("");
      onChange(parsed);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <div className="flex flex-col gap-1 px-4 pb-3">
      <textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        onBlur={commit}
        placeholder={placeholder}
        spellCheck={false}
        rows={5}
        className={`resize-y font-mono text-[12px] ${inputClass}`}
      />
      {error && <div className="text-[12px] text-[#FF6961]">JSON inválido: {error}</div>}
    </div>
  );
}

function McpStatus() {
  const [status, setStatus] = useState<{ name: string; ok: boolean; detail: string }[] | null>(null);
  const refresh = () => {
    setStatus(null);
    invoke<{ name: string; ok: boolean; detail: string }[]>("mcp_status").then(setStatus);
  };
  useEffect(refresh, []);
  return (
    <div className="flex flex-col gap-1 px-4 pb-3 text-[12px]">
      {status === null ? (
        <span className="text-white/45">Conectando aos servidores…</span>
      ) : status.length === 0 ? (
        <span className="text-white/45">Nenhum servidor configurado.</span>
      ) : (
        status.map((s) => (
          <div key={s.name} className="flex gap-2">
            <span className={s.ok ? "text-[#30D158]" : "text-[#FF6961]"}>●</span>
            <span className="font-medium">{s.name}</span>
            <span className="truncate text-white/45">{s.detail}</span>
          </div>
        ))
      )}
      <button onClick={refresh} className="self-start text-white/55 underline-offset-2 hover:underline">
        Atualizar
      </button>
    </div>
  );
}

/** A local engine that is downloaded once (Whisper), with a progress button. */
function DownloadRow({ label, ready: readyCmd, install, readyHint, missingHint }: {
  label: string;
  ready: string;
  install: string;
  readyHint: string;
  missingHint: string;
}) {
  const [ready, setReady] = useState<boolean | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    invoke<boolean>(readyCmd).then(setReady);
  }, [readyCmd]);
  const start = () => {
    setError("");
    setProgress(0);
    const channel = new Channel<number>();
    channel.onmessage = setProgress;
    invoke(install, { onProgress: channel })
      .then(() => {
        setReady(true);
      })
      .catch((e) => setError(String(e)))
      .finally(() => setProgress(null));
  };
  return (
    <Row label={label} hint={error || (ready ? readyHint : missingHint)}>
      {ready === false && (
        <button
          onClick={start}
          disabled={progress !== null}
          className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] tabular-nums hover:bg-white/[0.12] disabled:opacity-60"
        >
          {progress === null ? "Baixar" : `${progress}%`}
        </button>
      )}
    </Row>
  );
}

function DockSlider({
  label,
  hint,
  value,
  min,
  max,
  step = 1,
  unit,
  disabled,
  onChange,
}: {
  label: string;
  hint?: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  unit: string;
  disabled?: boolean;
  onChange: (v: number) => void;
}) {
  return (
    <Row label={label} hint={hint} disabled={disabled}>
      <div className="flex w-56 items-center gap-3">
        <Slider value={value} min={min} max={max} step={step} onChange={onChange} />
        <span className="w-11 text-right text-[12px] tabular-nums text-white/50">
          {value}
          {unit}
        </span>
      </div>
    </Row>
  );
}

interface Page {
  id: string;
  group: string;
  label: string;
  icon: LucideIcon;
  /** Tile color as "r g b". */
  rgb: string;
  description: string;
  content: React.ReactNode;
}

const GROUPS = [
  { id: "geral", label: "Geral" },
  { id: "ia", label: "Inteligência" },
  { id: "contas", label: "Contas" },
];

function IconTile({ icon: Icon, rgb, size }: { icon: LucideIcon; rgb: string; size: number }) {
  return (
    <span
      className="relative grid shrink-0 place-items-center rounded-[28%] text-white"
      style={{
        width: size,
        height: size,
        background: `linear-gradient(160deg, rgb(${rgb}), rgb(${rgb} / 0.72))`,
        boxShadow: `inset 0 0.5px 0 rgb(255 255 255 / 0.35), 0 2px 8px rgb(${rgb} / 0.25)`,
      }}
    >
      <Icon size={Math.round(size * 0.58)} strokeWidth={2.1} />
    </span>
  );
}

export function SettingsWindow() {
  const s = useSettings();
  const [autostart, setAutostart] = useState(false);
  const [conflicts, setConflicts] = useState<string[]>([]);

  useEffect(() => {
    invoke<boolean>("get_autostart").then(setAutostart).catch(() => {});
    const refresh = () => invoke<string[]>("shortcut_conflicts").then(setConflicts);
    refresh();
    const unlisten = listen("settings://changed", refresh);
    return () => void unlisten.then((off) => off());
  }, []);
  const shortcutHint = (combo: string, hint: string) =>
    conflicts.includes(combo) ? "Em uso por outro programa. Escolha outra combinação." : hint;

  const pages: Page[] = [
    {
      id: "aparencia",
      group: "geral",
      label: "Aparência",
      icon: Palette,
      rgb: "10 132 255",
      description: "Posição, tamanho, cores e material da ilha",
      content: (
        <>
          <Section>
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
      <Row label="Material" hint="Liquid Glass deixa a ilha translúcida, com reflexo nas bordas">
        <Segmented
          value={s.material}
          options={[
            { value: "solid", label: "Sólido" },
            { value: "glass", label: "Liquid Glass" },
          ]}
          onChange={(material) => updateSettings({ material })}
        />
      </Row>
      <Row label="Cor automática" hint="Fica branca sobre fundos escuros e volta a ser preta nos claros">
        <Toggle checked={s.adaptiveColor} onChange={(adaptiveColor) => updateSettings({ adaptiveColor })} />
      </Row>
      <Row label="Reduzir movimento" hint="Troca as molas por transições curtas">
        <Toggle checked={s.reducedMotion} onChange={(reducedMotion) => updateSettings({ reducedMotion })} />
      </Row>
      <Row label="Mostrar em tela cheia" hint="Mantém a ilha visível sobre vídeos e jogos em tela cheia">
        <Toggle checked={s.showInFullscreen} onChange={(showInFullscreen) => updateSettings({ showInFullscreen })} />
      </Row>
          </Section>
        </>
      ),
    },
    {
      id: "dock",
      group: "geral",
      label: "Dock",
      icon: PanelBottom,
      rgb: "10 132 255",
      description: "Barra de apps no lugar da barra de tarefas do Windows",
      content: (
        <>
          <Section>
      <Row label="Dock no lugar da barra de tarefas" hint="Esconde a barra do Windows e mostra os apps fixados e abertos; desligar devolve a barra como estava">
        <Toggle checked={s.dock} onChange={(dock) => updateSettings({ dock })} />
      </Row>
          </Section>
          <Section title="Tamanho">
      <DockSlider label="Ícones" value={s.dockIconSize} min={28} max={80} unit="px" onChange={(dockIconSize) => updateSettings({ dockIconSize })} />
      <DockSlider label="Espessura da barra" hint="Espaço entre os ícones e a borda da barra" value={s.dockPadding} min={2} max={20} unit="px" onChange={(dockPadding) => updateSettings({ dockPadding })} />
      <DockSlider label="Espaço entre ícones" value={s.dockGap} min={0} max={20} unit="px" onChange={(dockGap) => updateSettings({ dockGap })} />
      <DockSlider label="Distância da borda" value={s.dockMargin} min={0} max={30} unit="px" onChange={(dockMargin) => updateSettings({ dockMargin })} />
          </Section>
          <Section title="Animação">
      <Row label="Aumentar ao passar o mouse" hint="Os ícones perto do cursor crescem">
        <Toggle checked={s.dockMagnify} onChange={(dockMagnify) => updateSettings({ dockMagnify })} />
      </Row>
      <DockSlider
        label="Quanto aumenta"
        value={Math.round(s.dockZoom * 100)}
        min={120}
        max={220}
        step={10}
        unit="%"
        disabled={!s.dockMagnify}
        onChange={(zoom) => updateSettings({ dockZoom: zoom / 100 })}
      />
      <Row label="Nome do app ao passar o mouse">
        <Toggle checked={s.dockLabels} onChange={(dockLabels) => updateSettings({ dockLabels })} />
      </Row>
          </Section>
          <Section title="Visual e janelas">
      <DockSlider label="Fundo da barra" hint="0% deixa só os ícones" value={Math.round(s.dockOpacity * 100)} min={0} max={100} step={5} unit="%" onChange={(o) => updateSettings({ dockOpacity: o / 100 })} />
      <Row label="Reservar espaço" hint="Janelas maximizadas param acima do dock em vez de passar por baixo">
        <Toggle checked={s.dockReserve} onChange={(dockReserve) => updateSettings({ dockReserve })} />
      </Row>
          </Section>
        </>
      ),
    },
    {
      id: "comportamento",
      group: "geral",
      label: "Comportamento",
      icon: EyeOff,
      rgb: "142 142 147",
      description: "Quando a ilha aparece e como a tela se ajusta",
      content: (
        <>
          <Section title="Esconder em apps">
      <AppList field="hideInApps" hint="A ilha some enquanto este app estiver em foco" />
          </Section>
          <Section title="Modo Jogo: fechar ao ativar">
      <AppList field="gameModeClose" hint="Recebe um pedido para fechar, como clicar no X; nada é encerrado à força" />
          </Section>
          <Section title="Perfis de tela por app">
      <DisplayByApp />
          </Section>
          <Section title="Sistema">
      <Row label="Não incomodar durante o foco" hint="Liga o Não incomodar do Windows enquanto o timer de foco roda">
        <Toggle checked={s.focusDnd} onChange={(focusDnd) => updateSettings({ focusDnd })} />
      </Row>
      <Row label="Iniciar com o Windows">
        <Toggle
          checked={autostart}
          onChange={(on) => invoke("set_autostart", { enabled: on }).then(() => setAutostart(on))}
        />
      </Row>
          </Section>
        </>
      ),
    },
    {
      id: "modulos",
      group: "geral",
      label: "Módulos",
      icon: Puzzle,
      rgb: "48 209 88",
      description: "Abas que aparecem na ilha",
      content: (
        <>
          <Section>
      {modules.map((m) => (
        <Row key={m.id} label={m.label}>
          <Toggle
            checked={isModuleEnabled(s, m.id)}
            onChange={(on) => updateSettings({ modules: { ...s.modules, [m.id]: on } })}
          />
        </Row>
      ))}
          </Section>
        </>
      ),
    },
    {
      id: "atalhos",
      group: "geral",
      label: "Atalhos",
      icon: Keyboard,
      rgb: "255 159 10",
      description: "Combinações de teclas globais",
      content: (
        <>
          <Section>
      <Row label="Abrir e fechar a ilha" hint={shortcutHint(s.shortcut, "Clique e pressione a combinação. Esc cancela.")}>
        <ShortcutRecorder value={s.shortcut} onChange={(shortcut) => updateSettings({ shortcut })} />
      </Row>
          </Section>
        </>
      ),
    },
    {
      id: "ia",
      group: "ia",
      label: "Assistente",
      icon: Sparkles,
      rgb: "191 90 242",
      description: "Modelo, voz, memória e chave da API",
      content: (
        <>
          <Section>
      <SecretField
        name="anthropic_api_key"
        label="Chave da API da Anthropic"
        placeholder="sk-ant-…"
        hint="Fica no Gerenciador de Credenciais do Windows, nunca em arquivo"
      />
      <ApiCost />
      <Row label="Modelo">
        <Segmented
          value={s.aiModel}
          options={[
            { value: "claude-opus-5-5", label: "Opus 5.5" },
            { value: "claude-sonnet-5-5", label: "Sonnet 5.5" },
            { value: "claude-haiku-5-5", label: "Haiku 5.5" },
          ]}
          onChange={(aiModel) => updateSettings({ aiModel })}
        />
      </Row>
      <Row label="Raciocínio" hint="Mais profundo responde melhor, mas demora e custa mais">
        <Segmented
          value={s.aiEffort}
          options={[
            { value: "low", label: "Rápido" },
            { value: "medium", label: "Equilibrado" },
            { value: "high", label: "Profundo" },
          ]}
          onChange={(aiEffort) => updateSettings({ aiEffort })}
        />
      </Row>
      <Row label="Cofre do Obsidian" hint="Pasta do cofre. A memória da IA fica em IA/Memória.">
        <input
          value={s.vaultPath}
          onChange={(e) => updateSettings({ vaultPath: e.target.value })}
          placeholder="C:\Users\você\Documents\Cofre"
          spellCheck={false}
          className={`w-64 ${inputClass}`}
        />
      </Row>
      <Row label="Atalho do chat" hint={shortcutHint(s.chatShortcut, "Abre a ilha direto na conversa")}>
        <ShortcutRecorder value={s.chatShortcut} onChange={(chatShortcut) => updateSettings({ chatShortcut })} />
      </Row>
      <DownloadRow
        label="Reconhecimento de voz"
        ready="voice_ready"
        install="voice_install"
        readyHint="Whisper local instalado: grátis e offline"
        missingHint="Whisper local (large-v3-turbo), roda no seu PC. Download único de ~550 MB."
      />
      <Row label="Vocabulário da voz" hint="Nomes que o reconhecimento costuma errar, separados por vírgula">
        <input
          value={s.voiceVocabulary}
          onChange={(e) => updateSettings({ voiceVocabulary: e.target.value })}
          placeholder="SoftExpert, Tim Maia, Mac DeMarco"
          spellCheck={false}
          className={`w-64 ${inputClass}`}
        />
      </Row>
      <Row label="Atalho para falar" hint={shortcutHint(s.voiceShortcut, "Abre a ilha já ouvindo")}>
        <ShortcutRecorder value={s.voiceShortcut} onChange={(voiceShortcut) => updateSettings({ voiceShortcut })} />
      </Row>
      <Row label="Enviar quando eu parar de falar" hint="Desligado, a gravação só termina quando você clica no microfone de novo">
        <Toggle checked={s.voiceAutoStop} onChange={(voiceAutoStop) => updateSettings({ voiceAutoStop })} />
      </Row>
      <Row label="Ativar com “Hey Navi”" hint="Fica escutando “Hey Navi” ou “OK Navi” (reconhecimento do Windows, local) e abre a IA já ouvindo">
        <Toggle checked={s.wakeWord} onChange={(wakeWord) => updateSettings({ wakeWord })} />
      </Row>
      <Row label="Log de ações" hint="Tudo o que a IA executou, com data e resultado">
        <button
          onClick={() => invoke("open_action_log")}
          className="rounded-lg bg-white/[0.08] px-3 py-1.5 text-[12.5px] hover:bg-white/[0.12]"
        >
          Abrir
        </button>
      </Row>
          </Section>
        </>
      ),
    },
    {
      id: "ferramentas",
      group: "ia",
      label: "Ferramentas",
      icon: Wrench,
      rgb: "100 210 255",
      description: "O que a IA pode fazer no seu PC e nas suas contas",
      content: (
        <>
          <Section>
      {TOOL_MODULES.map((m) => (
        <Row key={m.id} label={m.label} hint={m.hint}>
          <Toggle
            checked={isModuleEnabled(s, m.id)}
            onChange={(on) => updateSettings({ modules: { ...s.modules, [m.id]: on } })}
          />
        </Row>
      ))}
      <Row label="Permissões do Claude Code" hint="O que as sessões podem fazer sozinhas ao receber um prompt da ilha">
        <Segmented
          value={s.claudeCodePermissionMode}
          options={[
            { value: "plan", label: "Só planejar" },
            { value: "default", label: "Só ler" },
            { value: "acceptEdits", label: "Editar arquivos" },
          ]}
          onChange={(claudeCodePermissionMode) => updateSettings({ claudeCodePermissionMode })}
        />
      </Row>
      <Row label="Apps" hint="Apelidos para open_app: nome → caminho, URL ou atalho" children={null} />
      <JsonField
        value={s.apps}
        onChange={(apps) => updateSettings({ apps })}
        placeholder={`{
  "softexpert": "https://suaempresa.softexpert.com",
  "projetos": "C:\\Users\\você\\Projetos"
}`}
      />
      <Row label="Servidores MCP" hint="Mesmo formato do Claude Desktop" children={null} />
      <JsonField
        value={s.mcpServers}
        onChange={(mcpServers) => updateSettings({ mcpServers })}
        placeholder={`{
  "filesystem": {
"command": "npx",
"args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\Users\\você"]
  }
}`}
      />
      <McpStatus />
          </Section>
        </>
      ),
    },
    {
      id: "google",
      group: "contas",
      label: "Google",
      icon: CalendarDays,
      rgb: "66 133 244",
      description: "Agenda e Gmail",
      content: (
        <>
          <Section>
      <GoogleCalendar />
          </Section>
        </>
      ),
    },
    {
      id: "whatsapp",
      group: "contas",
      label: "WhatsApp",
      icon: MessageCircle,
      rgb: "37 211 102",
      description: "Leitura das conversas para resumos e apontamentos",
      content: (
        <>
          <Section>
      <WhatsApp />
          </Section>
        </>
      ),
    },
    {
      id: "discord",
      group: "contas",
      label: "Discord",
      icon: Headphones,
      rgb: "88 101 242",
      description: "Controle da call: volume e mudo por pessoa",
      content: (
        <>
          <Section>
      <Discord />
          </Section>
        </>
      ),
    },
    {
      id: "spotify",
      group: "contas",
      label: "Spotify",
      icon: Music,
      rgb: "29 185 84",
      description: "Conta, curtidas e música por app",
      content: (
        <>
          <Section>
      <Spotify />
          </Section>
        </>
      ),
    },
  ];
  const [pageId, setPageId] = useState(pages[0].id);
  const page = pages.find((p) => p.id === pageId) ?? pages[0];

  return (
    <div className="flex h-full text-white">
      <nav className="flex w-[216px] shrink-0 flex-col gap-5 overflow-y-auto border-r border-white/[0.06] bg-black/20 px-3 py-5 [scrollbar-width:none]">
        <div className="flex items-center gap-2.5 px-2">
          <div className="h-[18px] w-[42px] rounded-full bg-black shadow-[inset_0_0_0_0.5px_rgba(255,255,255,0.18),0_0_14px_rgba(10,132,255,0.25)]" />
          <div className="leading-tight">
            <div className="text-[15px] font-semibold tracking-tight">Navi</div>
            <div className="text-[11px] text-white/40">Configurações</div>
          </div>
        </div>
        {GROUPS.map((g) => (
          <div key={g.id} className="flex flex-col gap-0.5">
            <div className="px-2 pb-1 text-[10.5px] font-semibold uppercase tracking-[0.08em] text-white/30">{g.label}</div>
            {pages
              .filter((p) => p.group === g.id)
              .map((p) => (
                <button
                  key={p.id}
                  onClick={() => setPageId(p.id)}
                  className={`relative flex items-center gap-2.5 rounded-lg px-2 py-[5px] text-left text-[13px] transition-colors ${
                    p.id === page.id ? "text-white" : "text-white/65 hover:bg-white/[0.04] hover:text-white"
                  }`}
                >
                  {p.id === page.id && (
                    <motion.span
                      layoutId="settings-nav"
                      className="absolute inset-0 rounded-lg bg-white/[0.09] shadow-[inset_0_0_0_0.5px_rgba(255,255,255,0.08)]"
                      transition={{ type: "spring", stiffness: 500, damping: 38 }}
                    />
                  )}
                  <IconTile icon={p.icon} rgb={p.rgb} size={22} />
                  <span className="relative">{p.label}</span>
                </button>
              ))}
          </div>
        ))}
        <p className="mt-auto px-2 text-[11px] leading-snug text-white/30">As mudanças são aplicadas na hora.</p>
      </nav>
      <main className="min-w-0 flex-1 overflow-y-auto [scrollbar-width:thin]" key={page.id}>
        <motion.div
          initial={{ opacity: 0, y: 6 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.22, ease: [0.2, 0.8, 0.2, 1] }}
          className="mx-auto flex max-w-[640px] flex-col gap-6 px-8 py-7"
        >
          <header className="flex items-center gap-3.5">
            <IconTile icon={page.icon} rgb={page.rgb} size={40} />
            <div>
              <h1 className="text-[21px] font-semibold tracking-tight">{page.label}</h1>
              <p className="text-[12.5px] text-white/45">{page.description}</p>
            </div>
          </header>
          {page.content}
        </motion.div>
      </main>
    </div>
  );
}
