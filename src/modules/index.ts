import { aiModule } from "./ai";
import { mediaModule } from "./media";
import { notificationsModule } from "./notifications";
import { systemModule } from "./system";
import { timerModule } from "./timer";
import type { IslandModule } from "./types";

export const modules: IslandModule[] = [aiModule, mediaModule, timerModule, notificationsModule, systemModule];
