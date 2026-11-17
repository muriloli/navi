import { useEffect, useMemo, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";

/** Must match `GLASS_MARGIN` in island.rs. */
const GLASS_MARGIN = 16;
const FRAME_MS = 80;
/** Width of the refracting rim, and how far it bends the backdrop. */
const BEZEL = 14;
const REFRACTION = -44;

/**
 * Displacement map for a rounded rect: neutral grey in the middle, red ramps left→right and blue
 * top→bottom at the rim, so feDisplacementMap pulls the backdrop inward like a lens edge.
 */
function displacementMap(w: number, h: number, r: number) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}">
<defs>
<linearGradient id="x"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#f00"/></linearGradient>
<linearGradient id="y" x2="0" y2="1"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#00f"/></linearGradient>
<filter id="b"><feGaussianBlur stdDeviation="${BEZEL / 2}"/></filter>
</defs>
<rect width="${w}" height="${h}" fill="url(#x)"/>
<rect width="${w}" height="${h}" fill="url(#y)" style="mix-blend-mode:screen"/>
<rect x="${BEZEL}" y="${BEZEL}" width="${Math.max(w - 2 * BEZEL, 0)}" height="${Math.max(h - 2 * BEZEL, 0)}" rx="${Math.max(r - BEZEL / 2, 0)}" fill="#808080" filter="url(#b)"/>
</svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

/**
 * Live, refracted copy of the screen behind the pill. The window is transparent, so CSS
 * backdrop-filter has nothing to sample; island.rs grabs the backdrop instead and hides the
 * island from capture while this is mounted.
 */
export function GlassBackdrop({ w, h, radius, active }: { w: number; h: number; radius: number; active: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const map = useMemo(() => displacementMap(w, h, radius), [w, h, radius]);

  useEffect(() => {
    invoke("island_glass", { on: true }).catch(console.error);
    return () => void invoke("island_glass", { on: false }).catch(console.error);
  }, []);

  useEffect(() => {
    if (!active) return;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const frame = async () => {
      try {
        const buf = await invoke<ArrayBuffer>("island_backdrop");
        const view = new DataView(buf);
        const [cw, ch] = [view.getUint32(0, true), view.getUint32(4, true)];
        const c = canvas.current;
        if (c && !stopped) {
          if (c.width !== cw) c.width = cw;
          if (c.height !== ch) c.height = ch;
          c.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(buf, 8, cw * ch * 4), cw, ch), 0, 0);
        }
      } catch {
        // Pill hidden or capture briefly unavailable; the next frame retries.
      }
      if (!stopped) timer = setTimeout(frame, FRAME_MS);
    };
    frame();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [active]);

  return (
    <>
      <svg width="0" height="0" className="absolute">
        <filter id="navi-glass" x="0" y="0" width="1" height="1" primitiveUnits="userSpaceOnUse" colorInterpolationFilters="sRGB">
          <feGaussianBlur in="SourceGraphic" stdDeviation="2.5" result="blur" />
          <feImage href={map} x={GLASS_MARGIN} y={GLASS_MARGIN} width={w} height={h} preserveAspectRatio="none" result="map" />
          <feDisplacementMap in="blur" in2="map" scale={REFRACTION} xChannelSelector="R" yChannelSelector="B" />
        </filter>
      </svg>
      <canvas
        ref={canvas}
        className="pointer-events-none absolute left-1/2"
        style={{
          top: -GLASS_MARGIN,
          width: w + 2 * GLASS_MARGIN,
          height: h + 2 * GLASS_MARGIN,
          transform: "translateX(-50%)",
          opacity: active ? 1 : 0,
          filter: "url(#navi-glass) saturate(1.6) brightness(1.05)",
        }}
      />
    </>
  );
}
