import { useEffect, useState } from "react";
import { AnimatePresence, motion, type Transition } from "motion/react";
import { Settings2, Timer } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { isModuleEnabled, useSettings, type Settings } from "../settings/store";
import { modules } from "../modules";
import type { IslandModule } from "../modules/types";
import { useMedia } from "../modules/media/store";
import { Artwork, Visualizer } from "../modules/media/parts";
import { isActive, TimerCompact, useTimer } from "../modules/timer";
import { dismissActivity, useActivities } from "./activities";
import { islandState } from "./state";
import { GlassBackdrop } from "./glass";

// Must match the main window size in tauri.conf.json.
const WINDOW_WIDTH = 800;
const COMPACT_HEIGHT = 34;
// Resting size over a fullscreen window when the island stays visible there.
const SLIM_WIDTH = 96;
const SLIM_HEIGHT = 5;
const EXPANDED_WIDTH = 600;
const HEADER_HEIGHT = 48;
const DEFAULT_TAB_HEIGHT = 200;
const HOVER_OPEN_DELAY_MS = 30;
const HOVER_CLOSE_DELAY_MS = 120;

const SPRING_OPEN: Transition = { type: "spring", visualDuration: 0.32, bounce: 0.3 };
const SPRING_CLOSE: Transition = { type: "spring", visualDuration: 0.28, bounce: 0.2 };
const INSTANT: Transition = { duration: 0.12 };
const CONTENT_IN: Transition = { duration: 0.2, ease: [0.2, 0.8, 0.2, 1] };
const CONTENT_OUT: Transition = { duration: 0.14, ease: "easeIn" };

/** Decided in island.rs: hidden by a fullscreen window or a `hideInApps` app, or, with
 * `showInFullscreen` on, resting as a thin bar over the fullscreen window until hovered. */
type Presence = "shown" | "slim" | "hidden";

let modulesStarted = false;

function useWindowSignals() {
  const [hovered, setHovered] = useState(false);
  const [presence, setPresence] = useState<Presence>("shown");
  const [darkBackdrop, setDarkBackdrop] = useState(false);

  useEffect(() => {
    invoke<boolean>("is_backdrop_dark").then(setDarkBackdrop);
    invoke<Presence>("island_presence").then(setPresence);
    const unlisten = [
      listen<boolean>("island://hover", ({ payload }) => {
        setHovered(payload);
        if (!payload) islandState.set((s) => ({ ...s, pinned: false }));
      }),
      listen<Presence>("island://presence", ({ payload }) => setPresence(payload)),
      listen("island://toggle", () => islandState.set((s) => ({ ...s, pinned: !s.pinned }))),
      listen("island://chat", () => islandState.set((s) => ({ ...s, pinned: true, tab: "ai" }))),
      listen<boolean>("island://backdrop", ({ payload }) => setDarkBackdrop(payload)),
    ];
    return () => unlisten.forEach((p) => p.then((off) => off()));
  }, []);

  return { hovered, presence, darkBackdrop };
}

const hexToRgb = (hex: string) => {
  const n = parseInt(hex.replace("#", ""), 16);
  return `${(n >> 16) & 255} ${(n >> 8) & 255} ${n & 255}`;
};

function accentOf(settings: Settings, albumAccent: string | null) {
  return settings.accentMode === "album" ? albumAccent : hexToRgb(settings.accentColor);
}

function Compact({ showMedia, showTimer }: { showMedia: boolean; showTimer: boolean }) {
  return (
    <div className="flex h-full items-center justify-between pl-[6px] pr-3">
      <div>
        {showMedia ? (
          <Artwork size={22} radius={7} />
        ) : showTimer ? (
          <Timer size={16} className="ml-1 text-[#FF9F0A]" strokeWidth={2} />
        ) : null}
      </div>
      {showTimer ? <TimerCompact /> : showMedia ? <Visualizer /> : null}
    </div>
  );
}

function Expanded({ tabs, tab, onSelect }: { tabs: IslandModule[]; tab: IslandModule; onSelect: (id: string) => void }) {
  return (
    <div className="flex h-full flex-col">
      <div className="flex shrink-0 items-center gap-1 px-3" style={{ height: HEADER_HEIGHT }}>
        {tabs.map((m) => {
          const active = m.id === tab.id;
          return (
            <button
              key={m.id}
              onClick={() => onSelect(m.id)}
              className="relative flex h-8 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-medium"
            >
              {active && (
                <motion.span
                  layoutId="tab-highlight"
                  className="absolute inset-0 rounded-full bg-white/[0.12]"
                  transition={{ type: "spring", visualDuration: 0.35, bounce: 0.2 }}
                />
              )}
              <m.icon size={15} strokeWidth={1.75} className="relative transition-opacity" style={{ opacity: active ? 1 : 0.5 }} />
              <AnimatePresence initial={false}>
                {active && (
                  <motion.span
                    className="relative overflow-hidden whitespace-nowrap"
                    initial={{ opacity: 0, width: 0 }}
                    animate={{ opacity: 1, width: "auto" }}
                    exit={{ opacity: 0, width: 0 }}
                    transition={{ type: "spring", visualDuration: 0.3, bounce: 0.15 }}
                  >
                    {m.label}
                  </motion.span>
                )}
              </AnimatePresence>
            </button>
          );
        })}
        <div className="flex-1" />
        <button
          onClick={() => invoke("open_settings")}
          className="grid h-8 w-8 place-items-center rounded-full text-white/50 transition-colors hover:bg-white/10 hover:text-white"
          aria-label="Configurações"
        >
          <Settings2 size={16} strokeWidth={1.75} />
        </button>
      </div>
      <div className="relative flex-1">
        <AnimatePresence initial={false}>
          <motion.div
            key={tab.id}
            className="absolute inset-x-0 top-0"
            style={{ height: tab.height ?? DEFAULT_TAB_HEIGHT }}
            initial={{ opacity: 0, filter: "blur(8px)", y: 6 }}
            animate={{ opacity: 1, filter: "blur(0px)", y: 0, transition: CONTENT_IN }}
            exit={{ opacity: 0, filter: "blur(8px)", y: -4, transition: CONTENT_OUT }}
          >
            <tab.Tab />
          </motion.div>
        </AnimatePresence>
      </div>
    </div>
  );
}

export function Island() {
  const settings = useSettings();
  const media = useMedia();
  const timer = useTimer();
  const activities = useActivities();
  const { hovered, presence, darkBackdrop } = useWindowSignals();
  const fullscreen = presence === "hidden";
  const slim = presence === "slim";
  const { pinned, locked, tab: tabId } = islandState.use();
  const setTabId = (tab: string) => islandState.set((s) => ({ ...s, tab }));
  const [expanded, setExpanded] = useState(false);

  useEffect(() => {
    if (modulesStarted) return;
    modulesStarted = true;
    modules.forEach((m) => m.start?.());
  }, []);

  const wantsOpen = (hovered || pinned || locked) && !fullscreen;
  useEffect(() => {
    const t = setTimeout(() => setExpanded(wantsOpen), wantsOpen ? HOVER_OPEN_DELAY_MS : HOVER_CLOSE_DELAY_MS);
    return () => clearTimeout(t);
  }, [wantsOpen]);
  useEffect(() => islandState.set((s) => ({ ...s, expanded })), [expanded]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      (document.activeElement as HTMLElement | null)?.blur();
      islandState.set((s) => ({ ...s, pinned: false, locked: false }));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const activity = activities[0];
  useEffect(() => {
    if (!activity) return;
    const t = setTimeout(() => dismissActivity(activity.id), activity.durationMs);
    return () => clearTimeout(t);
  }, [activity?.id, activity?.version]);

  const tabs = modules.filter((m) => isModuleEnabled(settings, m.id));
  const tab = tabs.find((m) => m.id === tabId) ?? tabs[0];
  const showMedia = !!media.state?.isPlaying && isModuleEnabled(settings, "media");
  const showTimer = isActive(timer) && isModuleEnabled(settings, "timer");

  const mode = fullscreen ? "hidden" : expanded && tab ? "expanded" : activity ? "activity" : "compact";
  const size =
    mode === "expanded"
      ? { w: EXPANDED_WIDTH, h: HEADER_HEIGHT + (tab.height ?? DEFAULT_TAB_HEIGHT) }
      : mode === "activity"
        ? { w: activity.width, h: activity.height }
        : slim
          ? { w: SLIM_WIDTH, h: SLIM_HEIGHT }
          : { w: showMedia || showTimer ? 252 : 136, h: COMPACT_HEIGHT };
  const viewKey =
    mode === "expanded" ? "expanded" : mode === "activity" ? activity.id : slim ? "slim" : `compact-${+showMedia}${+showTimer}`;

  const notch = settings.position === "notch";
  const top = notch ? 0 : settings.offsetY;
  const { scale } = settings;
  // The radius used to be animated per mode (32 expanded, flat top in notch), from a number
  // (17) to a string ("17px"). That spring computed NaN, never settled and re-rendered the
  // pill on every frame forever, and the browser dropped the invalid value, so the pill
  // always showed 17px. A fixed radius keeps that look without the runaway animation.
  const radius = COMPACT_HEIGHT / 2;

  useEffect(() => {
    const rect =
      mode === "hidden"
        ? { x: 0, y: 0, width: 0, height: 0 }
        : { x: (WINDOW_WIDTH - size.w * scale) / 2, y: top, width: size.w * scale, height: size.h * scale };
    invoke("set_island_rect", { rect });
  }, [mode, size.w, size.h, top, scale]);

  const light = settings.adaptiveColor && darkBackdrop;
  const glassSetting = settings.material === "glass";
  const glass = glassSetting && (mode === "expanded" || mode === "activity");
  const accent = accentOf(settings, media.accent);
  const glow = accent && settings.glow > 0 && (mode !== "compact" || (showMedia && !slim)) ? settings.glow : 0;
  const glowColor = accent ?? "0 0 0";
  const boxShadow = [
    `0 0 ${12 + 26 * glow}px rgb(${glowColor} / ${glow ? 0.12 + 0.3 * glow : 0})`,
    `0 10px 30px rgb(0 0 0 / ${mode === "expanded" ? 0.35 : 0})`,
    ...(glass
      ? ["inset 0 1px 0.5px rgb(255 255 255 / 0.45)", "inset 0 -1px 1px rgb(255 255 255 / 0.12)", "inset 0 0 0 0.5px rgb(255 255 255 / 0.22)"]
      : [`inset 0 0 0 0.5px rgb(${light ? "0 0 0" : "255 255 255"} / 0.07)`]),
  ].join(", ");

  const reduced = settings.reducedMotion;
  const spring = reduced ? INSTANT : mode === "compact" || mode === "hidden" ? SPRING_CLOSE : SPRING_OPEN;

  return (
    <div className="pointer-events-none fixed inset-0">
      <motion.div
        className="pointer-events-auto absolute left-1/2 overflow-hidden text-white"
        style={{
          top,
          x: "-50%",
          scale,
          transformOrigin: "50% 0%",
          borderRadius: radius,
          ...(light && ({ "--fg": "0 0 0", "--bg": "255 255 255" } as React.CSSProperties)),
        }}
        initial={{ width: COMPACT_HEIGHT, height: COMPACT_HEIGHT, opacity: 0 }}
        animate={{
          width: size.w,
          height: size.h,
          y: mode === "hidden" ? -(size.h * scale + top + 12) : 0,
          opacity: mode === "hidden" ? 0 : 1,
          boxShadow,
          backgroundColor: glass
            ? `rgba(${light ? "255,255,255" : "18,18,22"},${mode === "expanded" ? 0.9 : 0.78})`
            : light ? "#fff" : "#000",
        }}
        transition={{ ...spring, opacity: { duration: 0.2 }, boxShadow: { duration: 0.6 }, backgroundColor: { duration: 0.35 } }}
      >
        {glassSetting && <GlassBackdrop w={size.w} h={size.h} radius={radius} active={glass} />}
        {glass && (
          <>
            <motion.div
              className="pointer-events-none absolute inset-0"
              animate={{ backgroundColor: `rgba(${light ? "255,255,255" : "12,12,16"},${mode === "expanded" ? 0.5 : 0.3})` }}
              transition={{ duration: 0.35 }}
            />
            <div
              className="pointer-events-none absolute inset-0"
              style={{ background: "linear-gradient(180deg, rgb(255 255 255 / 0.16), transparent 45%, rgb(255 255 255 / 0.04))" }}
            />
          </>
        )}
        <motion.div
          className="pointer-events-none absolute inset-0"
          style={{ background: `radial-gradient(120% 90% at 12% 0%, rgb(${glowColor} / 0.22), transparent 62%)` }}
          animate={{ opacity: mode === "expanded" && accent ? settings.glow : 0 }}
          transition={{ duration: 0.6 }}
        />
        <AnimatePresence initial={false}>
          <motion.div
            key={viewKey}
            className="absolute left-1/2 top-0"
            style={{ width: size.w, height: size.h, x: "-50%" }}
            initial={reduced ? { opacity: 0 } : { opacity: 0, filter: "blur(10px)", scale: 0.94 }}
            animate={{ opacity: 1, filter: "blur(0px)", scale: 1, transition: reduced ? INSTANT : CONTENT_IN }}
            exit={reduced ? { opacity: 0 } : { opacity: 0, filter: "blur(10px)", scale: 0.96, transition: CONTENT_OUT }}
          >
            {mode === "expanded" ? (
              <Expanded tabs={tabs} tab={tab} onSelect={setTabId} />
            ) : mode === "activity" ? (
              activity.content
            ) : (
              !slim && <Compact showMedia={showMedia} showTimer={showTimer} />
            )}
          </motion.div>
        </AnimatePresence>
      </motion.div>
    </div>
  );
}
