import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AnimatePresence, motion, useMotionValue, useSpring, useTransform, type MotionValue } from "motion/react";
import { useSettings } from "../settings/store";

interface AppWindow {
  hwnd: number;
  title: string;
  exe: string;
  app: string;
  icon: string[];
}

interface Pinned {
  name: string;
  path: string;
  app: string;
  target: string;
  folder: string;
}

interface Item {
  key: string;
  name: string;
  icon: string[];
  pin?: Pinned;
  windows: AppWindow[];
}

/** How far from the cursor (px) icons still grow. */
const REACH = 150;
const PINS_REFRESH_MS = 15_000;

const same = (a: string, b: string) => !!a && a.toLowerCase() === b.toLowerCase();

function belongs(pin: Pinned, w: AppWindow) {
  return same(pin.app, w.app) || same(pin.target, w.exe) || (!!pin.folder && w.exe.toLowerCase().startsWith(pin.folder.toLowerCase() + "\\"));
}

const exeName = (path: string) => {
  const name = path.split("\\").pop()!.replace(/\.exe$/i, "");
  return name.charAt(0).toUpperCase() + name.slice(1);
};

function items(pins: Pinned[], windows: AppWindow[]): Item[] {
  const claimed = new Set<number>();
  const pinned = pins.map((pin) => {
    const own = windows.filter((w) => !claimed.has(w.hwnd) && belongs(pin, w));
    own.forEach((w) => claimed.add(w.hwnd));
    return { key: pin.path, name: pin.name, icon: [pin.path], pin, windows: own };
  });
  const running = new Map<string, Item>();
  for (const w of windows) {
    if (claimed.has(w.hwnd)) continue;
    const key = (w.app || w.exe).toLowerCase();
    const item = running.get(key) ?? { key, name: exeName(w.exe), icon: w.icon, windows: [] };
    item.windows.push(w);
    running.set(key, item);
  }
  return [...pinned, ...running.values()];
}

const icons = new Map<string, Promise<string | null>>();
function useIcon(sources: string[]) {
  const key = sources[0]?.toLowerCase() ?? "";
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    if (!icons.has(key)) icons.set(key, invoke<string | null>("dock_icon", { sources }).catch(() => null));
    let live = true;
    icons.get(key)!.then((s) => live && setSrc(s));
    return () => void (live = false);
  }, [key]);
  return src;
}

interface Look {
  icon: number;
  magnified: number;
  labels: boolean;
}

function DockIcon({ item, active, mouseX, hovering, look }: { item: Item; active: number; mouseX: MotionValue<number>; hovering: boolean; look: Look }) {
  const ref = useRef<HTMLButtonElement>(null);
  const [over, setOver] = useState(false);
  const src = useIcon(item.icon);
  const [bounce, setBounce] = useState(0);
  const distance = useTransform(mouseX, (x) => {
    const r = ref.current?.getBoundingClientRect();
    return r ? x - (r.left + r.width / 2) : Infinity;
  });
  const size = useSpring(useTransform(distance, [-REACH, 0, REACH], [look.icon, look.magnified, look.icon]), { stiffness: 400, damping: 30, mass: 0.2 });
  const running = item.windows.length > 0;
  const focused = item.windows.some((w) => w.hwnd === active);

  const click = () => {
    if (!running) {
      if (item.pin) {
        setBounce((b) => b + 1);
        invoke("dock_launch", { path: item.pin.path }).catch(console.error);
      }
      return;
    }
    // Cycles through the app's windows; on the active one alone it minimizes it.
    const at = item.windows.findIndex((w) => w.hwnd === active);
    const next = at < 0 || item.windows.length === 1 ? item.windows[Math.max(at, 0)] : item.windows[(at + 1) % item.windows.length];
    invoke("dock_focus", { hwnd: next.hwnd });
  };

  return (
    <div className="relative flex flex-col items-center">
      <AnimatePresence>
        {over && hovering && look.labels && (
          <motion.div
            initial={{ opacity: 0, y: 4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.12 }}
            className="pointer-events-none absolute bottom-full mb-2 max-w-[260px] truncate whitespace-nowrap rounded-lg bg-[rgb(30_30_30/0.85)] px-2.5 py-1 text-[12.5px] text-white/90 ring-1 ring-white/10"
          >
            {item.name}
          </motion.div>
        )}
      </AnimatePresence>
      <motion.button
        ref={ref}
        onClick={click}
        onMouseEnter={() => setOver(true)}
        onMouseLeave={() => setOver(false)}
        style={{ width: size, height: size }}
        animate={bounce ? { y: [0, -18, 0, -8, 0] } : undefined}
        key={bounce}
        transition={{ duration: 0.7, ease: "easeOut" }}
        className="grid place-items-center"
        aria-label={item.name}
      >
        {src ? (
          <img src={src} alt="" draggable={false} className="h-full w-full object-contain" />
        ) : (
          <div className="h-[80%] w-[80%] rounded-[22%] bg-white/15" />
        )}
      </motion.button>
      <span className={`mt-[3px] h-[4px] w-[4px] rounded-full ${running ? (focused ? "bg-white" : "bg-white/55") : "bg-transparent"}`} />
    </div>
  );
}

export function Dock() {
  const [pins, setPins] = useState<Pinned[]>([]);
  const [snap, setSnap] = useState<{ windows: AppWindow[]; active: number }>({ windows: [], active: 0 });
  const [hover, setHover] = useState(false);
  const mouseX = useMotionValue(Infinity);
  const bar = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    const loadPins = () => invoke<Pinned[]>("dock_pinned").then(setPins);
    loadPins();
    const timer = setInterval(loadPins, PINS_REFRESH_MS);
    invoke<typeof snap>("dock_windows").then(setSnap);
    const offWindows = listen<typeof snap>("dock://windows", (e) => setSnap(e.payload));
    // The window stops getting mouse events once the cursor leaves the bar, so no mouseleave.
    const offHover = listen<boolean>("dock://hover", (e) => {
      setHover(e.payload);
      if (!e.payload) mouseX.set(Infinity);
    });
    return () => {
      clearInterval(timer);
      offWindows.then((f) => f());
      offHover.then((f) => f());
    };
  }, []);

  const settings = useSettings();
  const look: Look = {
    icon: settings.dockIconSize,
    magnified: settings.dockMagnify ? Math.round(settings.dockIconSize * settings.dockZoom) : settings.dockIconSize,
    labels: settings.dockLabels,
  };
  const list = items(pins, snap.windows);
  const pinnedCount = list.filter((i) => i.pin).length;

  // Clicks pass through everything but the bar, plus the room above it while magnified.
  useLayoutEffect(() => {
    const r = bar.current?.getBoundingClientRect();
    if (r) invoke("dock_rect", { x: r.left, y: hover ? 0 : r.top, w: r.width, h: hover ? r.bottom : r.height });
  });

  return (
    <div className="flex h-full w-full select-none flex-col items-center justify-end" style={{ paddingBottom: settings.dockMargin }}>
      <div
        ref={bar}
        onMouseMove={(e) => mouseX.set(e.clientX)}
        className="flex items-end pb-[3px] ring-1 ring-inset ring-white/15"
        style={{
          // Height must match geometry() in dock.rs: icon + padding + room for the running dot.
          height: look.icon + settings.dockPadding + 10,
          gap: settings.dockGap,
          paddingTop: settings.dockPadding,
          paddingInline: settings.dockPadding,
          borderRadius: (look.icon + settings.dockPadding) * 0.42,
          background: `rgb(36 36 38 / ${settings.dockOpacity})`,
        }}
      >
        {list.map((item, i) => (
          <div key={item.key} className="flex items-end" style={{ gap: settings.dockGap }}>
            {i === pinnedCount && pinnedCount > 0 && <div className="mx-1 mb-2 h-10 w-px self-center bg-white/20" />}
            <DockIcon key={`${look.icon}-${look.magnified}`} item={item} active={snap.active} mouseX={mouseX} hovering={hover} look={look} />
          </div>
        ))}
      </div>
    </div>
  );
}
