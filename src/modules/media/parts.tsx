import { AnimatePresence, motion } from "motion/react";
import { Music } from "lucide-react";
import { useMedia } from "./store";

export function Artwork({ size, radius, shadow = false }: { size: number; radius: number; shadow?: boolean }) {
  const { art, accent } = useMedia();
  return (
    <div
      className="relative shrink-0 overflow-hidden bg-white/10"
      style={{
        width: size,
        height: size,
        borderRadius: radius,
        boxShadow: shadow && accent ? `0 8px 28px rgb(${accent} / 0.35)` : undefined,
        transition: "box-shadow 0.6s",
      }}
    >
      <AnimatePresence initial={false}>
        {art ? (
          <motion.img
            key={art}
            src={art}
            className="absolute inset-0 h-full w-full object-cover"
            initial={{ opacity: 0, scale: 1.08, filter: "blur(6px)" }}
            animate={{ opacity: 1, scale: 1, filter: "blur(0px)" }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.45, ease: [0.2, 0.8, 0.2, 1] }}
          />
        ) : (
          <Music key="none" className="absolute inset-0 m-auto text-white/40" size={size * 0.45} strokeWidth={1.5} />
        )}
      </AnimatePresence>
    </div>
  );
}

const BAR_TIMINGS = [0.82, 0.61, 0.95, 0.7];

// ponytail: animated, not driven by real audio levels; IAudioMeterInformation peak would make it real.
export function Visualizer({ height = 14 }: { height?: number }) {
  const { state, accent } = useMedia();
  const playing = !!state?.isPlaying;
  return (
    <div className="flex items-center gap-[2.5px]" style={{ height }}>
      {BAR_TIMINGS.map((t, i) => (
        <span
          key={i}
          className="w-[3px] rounded-full"
          style={{
            height: "100%",
            background: accent ? `rgb(${accent})` : "rgb(var(--fg))",
            transform: playing ? undefined : "scaleY(0.25)",
            animation: playing ? `eq ${t}s ease-in-out ${i * -0.23}s infinite` : "none",
            transition: "transform 0.3s, background 0.6s",
          }}
        />
      ))}
    </div>
  );
}

export function TrackActivity() {
  const { state } = useMedia();
  return (
    <div className="flex h-full items-center gap-3 px-3.5">
      <Artwork size={46} radius={12} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-[14px] font-semibold leading-tight">{state?.title}</div>
        <div className="truncate text-[12.5px] text-white/55">{state?.artist}</div>
      </div>
      <Visualizer height={18} />
    </div>
  );
}
