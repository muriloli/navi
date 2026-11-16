import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createStore } from "../../lib/store";
import { getSettings } from "../../settings/store";

/** voiceName value for the local neural voice (Piper). Empty means automatic. */
export const PIPER = "piper";

const speakingStore = createStore({ speaking: false });
export const useSpeaking = speakingStore.use;

let piperReady = false;
export const checkPiper = () => invoke<boolean>("tts_ready").then((ready) => (piperReady = ready));
checkPiper();
listen<boolean>("voice://speaking", (e) => speakingStore.set({ speaking: e.payload }));

let pending = 0;

export const ptVoices = () => speechSynthesis.getVoices().filter((v) => v.lang.toLowerCase().startsWith("pt"));

const usePiper = () => piperReady && [PIPER, ""].includes(getSettings().voiceName);

function windowsVoice() {
  const name = getSettings().voiceName;
  const voices = ptVoices();
  return voices.find((v) => v.name === name) ?? voices[0];
}

const clean = (text: string) =>
  text
    .replace(/\*\*|`/g, "")
    .replace(/^\s*[-•]\s+/gm, "")
    .trim();

export function say(text: string) {
  const spoken = clean(text);
  if (!spoken) return;
  const rate = getSettings().voiceRate;
  if (usePiper()) {
    invoke("tts_speak", { text: spoken, rate });
    return;
  }
  const u = new SpeechSynthesisUtterance(spoken);
  u.voice = windowsVoice() ?? null;
  u.lang = "pt-BR";
  u.rate = rate;
  pending++;
  speakingStore.set({ speaking: true });
  u.onend = u.onerror = () => {
    pending = Math.max(0, pending - 1);
    if (!pending) speakingStore.set({ speaking: false });
  };
  speechSynthesis.speak(u);
}

export function stopSpeaking() {
  pending = 0;
  invoke("tts_stop");
  speechSynthesis.cancel();
  speakingStore.set({ speaking: false });
}

/** Speaks a streamed reply sentence by sentence, so speech starts before the reply ends. */
export function speaker() {
  let buffer = "";
  return {
    push(chunk: string) {
      buffer += chunk;
      const sentences = buffer.match(/[^.!?\n]*[.!?\n]+(\s|$)/g);
      if (!sentences) return;
      buffer = buffer.slice(sentences.join("").length);
      sentences.forEach(say);
    },
    end() {
      say(buffer);
      buffer = "";
    },
  };
}
