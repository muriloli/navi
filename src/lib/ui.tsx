import { motion } from "motion/react";

export function Slider({
  value,
  min = 0,
  max = 100,
  step = 1,
  onChange,
  color = "rgb(var(--fg))",
  className = "",
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  onChange: (v: number) => void;
  color?: string;
  className?: string;
}) {
  const pct = ((value - min) / (max - min)) * 100;
  return (
    <input
      type="range"
      min={min}
      max={max}
      step={step}
      value={value}
      onChange={(e) => onChange(Number(e.target.value))}
      className={`w-full ${className}`}
      style={{ "--pct": `${pct}%`, "--fill": color } as React.CSSProperties}
    />
  );
}

export function Toggle({ checked, onChange }: { checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <button
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className="relative h-[24px] w-[42px] shrink-0 rounded-full transition-colors duration-200"
      style={{ background: checked ? "#30D158" : "rgb(var(--fg) / 0.16)" }}
    >
      <motion.span
        className="absolute top-[2px] h-5 w-5 rounded-full bg-white shadow"
        animate={{ left: checked ? 20 : 2 }}
        transition={{ type: "spring", visualDuration: 0.25, bounce: 0.3 }}
      />
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (v: T) => void;
}) {
  return (
    <div className="flex rounded-[9px] bg-white/[0.08] p-[2px]">
      {options.map((o) => (
        <button key={o.value} onClick={() => onChange(o.value)} className="relative px-3 py-1 text-[12.5px]">
          {value === o.value && (
            <motion.span
              layoutId={`seg-${options.map((x) => x.value).join()}`}
              className="absolute inset-0 rounded-[7px] bg-white/[0.18] shadow"
              transition={{ type: "spring", visualDuration: 0.3, bounce: 0.2 }}
            />
          )}
          <span className="relative">{o.label}</span>
        </button>
      ))}
    </div>
  );
}
