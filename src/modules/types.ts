import type { ComponentType } from "react";
import type { LucideIcon } from "lucide-react";

export interface IslandModule {
  id: string;
  label: string;
  icon: LucideIcon;
  /** Content of the module's tab in the expanded island. */
  Tab: ComponentType;
  /** Expanded height for this tab; the island morphs between tabs of different heights. */
  height?: number;
  /** Runs once in the island window (event listeners, background work). */
  start?: () => void;
}
