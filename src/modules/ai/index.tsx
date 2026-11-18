import { Fragment, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { ArrowUp, Check, Copy, KeyRound, Mic, SquareTerminal, RotateCcw, ShieldAlert, Sparkles, Square, Wrench, X } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { IslandModule } from "../types";
import { showActivity } from "../../island/activities";
import { islandState } from "../../island/state";
import { useSettings } from "../../settings/store";
import {
  answer,
  cancel,
  hasApiKey,
  listen as listenVoice,
  onReplyDone,
  requestFocus,
  reset,
  send,
  setDraft,
  unqueue,
  useChat,
  wake,
  type ChatMessage,
} from "./store";

const prettyShortcut = (s: string) => s.replace(/Key|Digit/g, "").replace("Space", "Espaço").split("+").join(" + ");

/** Just **bold** and `code`; React escapes everything else. */
function RichText({ text }: { text: string }) {
  return (
    <>
      {text.split(/(\*\*[^*]+\*\*|`[^`]+`)/g).map((part, i) =>
        part.startsWith("**") && part.endsWith("**") && part.length > 4 ? (
          <strong key={i} className="font-semibold text-white">
            {part.slice(2, -2)}
          </strong>
        ) : part.startsWith("`") && part.endsWith("`") && part.length > 2 ? (
          <code key={i} className="rounded bg-white/10 px-1 py-px text-[12px]">
            {part.slice(1, -1)}
          </code>
        ) : (
          <Fragment key={i}>{part}</Fragment>
        ),
      )}
    </>
  );
}

function Thinking() {
  return (
    <div className="flex h-5 items-center gap-1">
      {[0, 1, 2].map((i) => (
        <motion.span
          key={i}
          className="h-1.5 w-1.5 rounded-full bg-white/60"
          animate={{ opacity: [0.25, 1, 0.25] }}
          transition={{ duration: 1.1, repeat: Infinity, delay: i * 0.18 }}
        />
      ))}
    </div>
  );
}

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const copy = () =>
    navigator.clipboard.writeText(text).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  return (
    <button
      onClick={copy}
      aria-label="Copiar"
      className="mt-1 flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] text-white/35 transition-colors hover:bg-white/10 hover:text-white group-hover:text-white/60"
    >
      {copied ? <Check size={12} className="text-[#30D158]" /> : <Copy size={12} />}
      {copied ? "Copiado" : "Copiar"}
    </button>
  );
}

function Message({ m, live }: { m: ChatMessage; live: boolean }) {
  if (m.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="max-w-[80%] whitespace-pre-wrap rounded-[18px] bg-white/[0.12] px-3.5 py-2 text-[13.5px] leading-snug">
          {m.text}
        </div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1.5 pr-8">
      {m.tools.map((label, i) => (
        <div key={i} className="flex items-center gap-1.5 text-[11.5px] text-white/40">
          <Wrench size={11} strokeWidth={2} />
          <span className="truncate">{label}</span>
        </div>
      ))}
      {m.text && (
        <div className="group flex flex-col items-start">
          <div className="select-text whitespace-pre-wrap text-[13.5px] leading-relaxed text-white/90">
            <RichText text={m.text} />
          </div>
          {!live && <CopyButton text={m.text} />}
        </div>
      )}
      {live && !m.text && !m.error && <Thinking />}
      {m.error && <div className="text-[12.5px] text-[#FF6961]">{m.error}</div>}
    </div>
  );
}

function ConfirmCard() {
  const { confirm } = useChat();
  return (
    <AnimatePresence>
      {confirm && (
        <motion.div
          initial={{ opacity: 0, y: 8, filter: "blur(6px)" }}
          animate={{ opacity: 1, y: 0, filter: "blur(0px)" }}
          exit={{ opacity: 0, y: 4, filter: "blur(6px)" }}
          className="mb-2 rounded-2xl bg-[#FF9F0A]/[0.12] p-3 ring-1 ring-inset ring-[#FF9F0A]/30"
        >
          <div className="flex items-center gap-2 text-[13px] font-medium">
            <ShieldAlert size={15} strokeWidth={2} className="text-[#FF9F0A]" />
            <span className="min-w-0 flex-1 truncate">{confirm.title}</span>
          </div>
          <pre className="mt-1.5 max-h-16 overflow-hidden whitespace-pre-wrap break-all font-mono text-[11px] leading-snug text-white/50">
            {confirm.detail}
          </pre>
          <div className="mt-2.5 flex justify-end gap-2">
            <button onClick={() => answer(false)} className="rounded-full bg-white/10 px-3.5 py-1 text-[12.5px] hover:bg-white/15">
              Negar
            </button>
            <button onClick={() => answer(true)} className="rounded-full bg-[#FF9F0A] px-3.5 py-1 text-[12.5px] font-medium text-[#1a1a1a]">
              Permitir
            </button>
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

function AiTab() {
  const { messages, busy, focusTick, listening, heard, voiceError, draft, queue } = useChat();
  const settings = useSettings();
  const [hasKey, setHasKey] = useState<boolean | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    hasApiKey().then(setHasKey);
    // An unmounting textarea doesn't fire blur, so release the lock here too.
    return () => islandState.set((s) => ({ ...s, locked: false }));
  }, []);
  useEffect(() => {
    if (focusTick) input.current?.focus();
  }, [focusTick, hasKey]);
  useEffect(() => {
    list.current?.scrollTo({ top: list.current.scrollHeight });
  }, [messages, queue]);
  useEffect(() => {
    const el = input.current;
    if (focusTick && el) el.setSelectionRange(el.value.length, el.value.length);
  }, [focusTick]);

  const submit = () => {
    if (!draft.trim()) return;
    send(draft);
    setDraft("");
  };
  const lock = (locked: boolean) => islandState.set((s) => ({ ...s, locked }));

  if (hasKey === null) return null;
  if (!hasKey) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 px-10 text-center">
        <KeyRound size={26} strokeWidth={1.5} className="text-white/40" />
        <div className="text-[13.5px] text-white/60">Adicione sua chave da API da Anthropic para conversar com o Claude.</div>
        <button onClick={() => invoke("open_settings")} className="rounded-full bg-white/10 px-4 py-1.5 text-[12.5px] hover:bg-white/15">
          Abrir configurações
        </button>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col px-4 pb-3">
      <div ref={list} className="flex-1 overflow-y-auto [scrollbar-width:none]">
        {messages.length ? (
          <div className="flex flex-col gap-3 py-1">
            {messages.map((m, i) => (
              <Message key={m.id} m={m} live={busy && i === messages.length - 1} />
            ))}
            {queue.map((q) => (
              <div key={q.id} className="flex items-center justify-end gap-1.5">
                <span className="text-[10.5px] uppercase tracking-wide text-white/30">Na fila</span>
                <div className="max-w-[80%] rounded-2xl rounded-br-md bg-white/[0.06] px-3 py-1.5 text-[13px] text-white/55 ring-1 ring-inset ring-dashed ring-white/15">
                  {q.text}
                </div>
                <button
                  onClick={() => unqueue(q.id)}
                  className="grid h-6 w-6 shrink-0 place-items-center rounded-full text-white/35 hover:bg-white/10 hover:text-white"
                  aria-label="Tirar da fila"
                >
                  <X size={12} />
                </button>
              </div>
            ))}
          </div>
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-white/40">
            <Sparkles size={24} strokeWidth={1.5} />
            <div className="text-[13px]">Pergunte qualquer coisa</div>
            <div className="text-[11.5px] text-white/30">{prettyShortcut(settings.chatShortcut)} abre o chat de qualquer lugar</div>
            <div className="text-[11.5px] text-white/30">{prettyShortcut(settings.voiceShortcut)} para falar</div>
          </div>
        )}
      </div>
      <ConfirmCard />
      {voiceError && <div className="mb-1.5 px-1 text-[11.5px] leading-snug text-[#FF6961]">{voiceError}</div>}
      <div className="flex items-end gap-2">
        {messages.length > 0 && !busy && (
          <button
            onClick={reset}
            className="grid h-9 w-9 shrink-0 place-items-center rounded-full text-white/45 hover:bg-white/10 hover:text-white"
            aria-label="Nova conversa"
          >
            <RotateCcw size={15} strokeWidth={1.75} />
          </button>
        )}
        <div className="flex min-h-9 flex-1 items-end rounded-[18px] bg-white/[0.08] pl-3.5 pr-1 ring-1 ring-inset ring-white/[0.06] focus-within:ring-white/20">
          <textarea
            ref={input}
            rows={1}
            value={listening ? heard : draft}
            readOnly={listening}
            onChange={(e) => setDraft(e.target.value)}
            onFocus={() => lock(true)}
            onBlur={() => lock(false)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
            placeholder={listening ? "Ouvindo…" : busy ? "Escreva; vai depois da resposta" : "Mensagem para o Claude"}
            className="max-h-24 flex-1 resize-none bg-transparent py-2 text-[13.5px] leading-5 outline-none placeholder:text-white/30 [field-sizing:content]"
          />
          {(!busy || listening) && !draft.trim() ? (
            <button
              onClick={listenVoice}
              className={`relative mb-1 grid h-7 w-7 shrink-0 place-items-center rounded-full ${listening ? "bg-[#FF453A] text-white" : "text-white/55 hover:bg-white/10 hover:text-white"}`}
              aria-label={listening ? "Parar de ouvir" : "Falar"}
            >
              {listening && (
                <motion.span
                  className="absolute inset-0 rounded-full bg-[#FF453A]"
                  animate={{ scale: [1, 1.6], opacity: [0.5, 0] }}
                  transition={{ duration: 1.2, repeat: Infinity }}
                />
              )}
              <Mic size={15} strokeWidth={2} className="relative" />
            </button>
          ) : (
          <button
            onClick={draft.trim() ? submit : cancel}
            className="mb-1 grid h-7 w-7 shrink-0 place-items-center rounded-full bg-white text-black"
            aria-label={draft.trim() ? (busy ? "Pôr na fila" : "Enviar") : "Parar"}
          >
            {draft.trim() ? <ArrowUp size={15} strokeWidth={2.25} /> : <Square size={11} fill="currentColor" strokeWidth={0} />}
          </button>
          )}
        </div>
      </div>
    </div>
  );
}

function ReplyActivity({ text }: { text: string }) {
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <div className="grid h-9 w-9 shrink-0 place-items-center rounded-full bg-white/10">
        <Sparkles size={17} strokeWidth={1.75} />
      </div>
      <div className="min-w-0 flex-1">
        <div className="text-[13.5px] font-semibold leading-tight">Claude respondeu</div>
        <div className="truncate text-[12.5px] text-white/55">{text.replace(/\s+/g, " ").replace(/\*\*|`/g, "")}</div>
      </div>
    </div>
  );
}

type ClaudeDone = { id: string; title: string; ok: boolean; text: string };

function ClaudeCodeActivity({ done }: { done: ClaudeDone }) {
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <div className={`grid h-9 w-9 shrink-0 place-items-center rounded-full ${done.ok ? "bg-[#D97757]/25 text-[#D97757]" : "bg-[#FF6961]/20 text-[#FF6961]"}`}>
        <SquareTerminal size={17} strokeWidth={1.75} />
      </div>
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13.5px] font-semibold leading-tight">
          {done.ok ? "Claude Code terminou" : "Claude Code falhou"} · {done.title}
        </div>
        <div className="truncate text-[12.5px] text-white/55">{done.text.replace(/\s+/g, " ").replace(/\*\*|`/g, "")}</div>
      </div>
    </div>
  );
}

export const aiModule: IslandModule = {
  id: "ai",
  label: "IA",
  icon: Sparkles,
  Tab: AiTab,
  height: 330,
  start() {
    listen("island://chat", requestFocus);
    listen("island://voice", listenVoice);
    listen("voice://wake", wake);
    listen<ClaudeDone>("claude://done", (e) =>
      showActivity({ id: `claude:${e.payload.id}`, width: 420, height: 64, durationMs: 8000, content: <ClaudeCodeActivity done={e.payload} /> }),
    );
    onReplyDone((text) => {
      if (text) showActivity({ id: "ai:done", width: 380, height: 64, durationMs: 5000, content: <ReplyActivity text={text} /> });
    });
  },
};
