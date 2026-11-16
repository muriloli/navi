import { createStore } from "../../lib/store";
import { getSettings } from "../../settings/store";

const speakingStore = createStore({ speaking: false });
export const useSpeaking = speakingStore.use;

let pending = 0;

export const ptVoices = () => speechSynthesis.getVoices().filter((v) => v.lang.toLowerCase().startsWith("pt"));

function voice() {
  const name = getSettings().voiceName;
  const voices = ptVoices();
  return voices.find((v) => v.name === name) ?? voices.find((v) => /natural|online/i.test(v.name)) ?? voices[0];
}

const clean = (text: string) =>
  text
    .replace(/\*\*|`/g, "")
    .replace(/^\s*[-•]\s+/gm, "")
    .trim();

function say(text: string) {
  const spoken = clean(text);
  if (!spoken) return;
  const u = new SpeechSynthesisUtterance(spoken);
  u.voice = voice() ?? null;
  u.lang = "pt-BR";
  u.rate = getSettings().voiceRate;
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
      const done = sentences.join("");
      buffer = buffer.slice(done.length);
      sentences.forEach(say);
    },
    end() {
      say(buffer);
      buffer = "";
    },
  };
}
