import { createStore } from "../lib/store";

export const islandState = createStore({
  expanded: false,
  /** Kept open by the shortcut or by a module (e.g. a pending confirmation) until the cursor leaves. */
  pinned: false,
  /** Kept open regardless of the cursor, e.g. while the user is typing. */
  locked: false,
  tab: "ai",
});
