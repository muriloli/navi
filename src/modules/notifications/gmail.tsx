import { Mail } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { dismissActivity, showActivity } from "../../island/activities";
import { getSettings, isModuleEnabled, updateSettings } from "../../settings/store";

interface NewMail {
  id: string;
  account: string;
  from: string;
  from_email: string;
  subject: string;
  snippet: string;
}

const POLL_MS = 60_000;
const ACTIVITY_ID = "gmail";

function mute(sender: string) {
  const { gmailMuted } = getSettings();
  if (!gmailMuted.includes(sender)) updateSettings({ gmailMuted: [...gmailMuted, sender] });
  dismissActivity(ACTIVITY_ID);
}

function MailActivity({ m }: { m: NewMail }) {
  return (
    <div className="flex h-full items-center gap-3 px-4">
      <Mail size={22} strokeWidth={1.75} className="shrink-0 text-rose-400" />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <span className="truncate text-[13.5px] font-semibold">{m.from}</span>
          <span className="shrink-0 truncate text-[11px] text-white/40">{m.account}</span>
        </div>
        <div className="truncate text-[12.5px] text-white/80">{m.subject || "(sem assunto)"}</div>
        <div className="truncate text-[12px] text-white/50">{m.snippet}</div>
      </div>
      <button
        onClick={() => mute(m.from_email)}
        title={`Não avisar mais e-mails de ${m.from_email}`}
        className="shrink-0 rounded-lg bg-white/[0.08] px-2.5 py-1 text-[11.5px] hover:bg-white/[0.14]"
      >
        Silenciar
      </button>
    </div>
  );
}

/** Pops new Gmail messages on the island, skipping muted senders. */
export function watchGmail() {
  const poll = () => {
    const s = getSettings();
    if (!isModuleEnabled(s, "gmail") || !s.googleAccounts.length) return;
    invoke<NewMail[]>("gmail_new").then(
      (mails) => {
        const shown = mails.filter((m) => !getSettings().gmailMuted.includes(m.from_email));
        const m = shown[shown.length - 1];
        if (m) showActivity({ id: ACTIVITY_ID, width: 440, height: 84, durationMs: 7000, content: <MailActivity m={m} /> });
      },
      () => {},
    );
  };
  poll();
  setInterval(poll, POLL_MS);
}
