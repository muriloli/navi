import { aiModule } from "./ai";
import { githubModule } from "./github";
import { discordModule } from "./discord";
import { displayModule } from "./display";
import { mediaModule } from "./media";
import { memoryModule } from "./memory";
import { notificationsModule } from "./notifications";
import { systemModule } from "./system";
import { tasksModule } from "./tasks";
import { timerModule } from "./timer";
import type { IslandModule } from "./types";

export const modules: IslandModule[] = [aiModule, mediaModule, timerModule, tasksModule, githubModule, memoryModule, notificationsModule, discordModule, displayModule, systemModule];
