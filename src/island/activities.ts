import type { ReactNode } from "react";
import { createStore } from "../lib/store";
import { islandState } from "./state";

/** A Live Activity: a transient state the island morphs into, then leaves. */
export interface Activity {
  id: string;
  width: number;
  height: number;
  durationMs: number;
  content: ReactNode;
}

type Queued = Activity & { version: number };

const store = createStore<Queued[]>([]);
let version = 0;

/**
 * Shows an activity; re-showing the same id updates it in place and restarts its timer.
 * Ignored while the island is expanded, since the user is already looking at it.
 */
export function showActivity(activity: Activity) {
  if (islandState.get().expanded) return;
  const item = { ...activity, version: ++version };
  store.set((list) =>
    list.some((a) => a.id === item.id) ? list.map((a) => (a.id === item.id ? item : a)) : [...list, item],
  );
}

export function dismissActivity(id: string) {
  store.set((list) => list.filter((a) => a.id !== id));
}

export const useActivities = store.use;
