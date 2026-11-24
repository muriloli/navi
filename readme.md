# Navi — Dynamic Island para Windows

Uma pílula preta no topo da tela que se transforma com física de mola: compacta quando ociosa,
expandida no hover e com Live Activities para eventos rápidos (troca de música, volume,
notificações, fim do timer).

Feita com Tauri 2 + React 18 + TypeScript + Tailwind + Rust. Baseada no
[Pillar](https://github.com/warpirate/pillar-dynamic-island-for-windows) (MIT).

## Baixar

Baixe o instalador `Navi_x.y.z_x64-setup.exe` da [última versão](https://github.com/muriloli/navi-releases/releases/latest)
e execute. O Windows pode mostrar o aviso do SmartScreen porque o instalador não é assinado:
clique em **Mais informações → Executar assim mesmo**.

Para publicar uma versão nova, suba o número em `src-tauri/tauri.conf.json` e envie a tag:
`git tag v0.2.0 && git push origin v0.2.0`. O GitHub Actions gera o instalador e cria o release.

## Rodar

Pré-requisitos: Node 20+, Rust (toolchain MSVC) e Visual Studio Build Tools com C++.

```bash
npm install
npx tauri dev
```

> Se o projeto estiver num caminho muito longo, o linker do MSVC falha com `LNK1104`.
> Nesse caso, aponte o diretório de build para um caminho curto:
> `set CARGO_TARGET_DIR=C:\Users\<você>\.cache\ilha-target`

Build de release (instalador em `src-tauri/target/release/bundle`):

```bash
npx tauri build
```

## Usar

- **Hover** na pílula expande; tirar o mouse recolhe.
- **Atalho global** (padrão `Alt+Shift+Space`) abre e fecha a ilha.
- **Chat com o Claude**: aba IA, ou `Alt+Shift+C` de qualquer lugar. Enter envia, Shift+Enter quebra
  linha, Esc fecha.
- **Foco**: timer de 5 a 45 min. Enquanto roda, liga o "Não incomodar" do Windows e desliga no fim
  (só se foi o timer que ligou). Não há API pública para isso; a Navi usa o mesmo objeto COM interno
  do painel Win+N (`src-tauri/src/focus.rs`), então pode quebrar numa atualização do Windows.
- **Configurações**: ícone de engrenagem na ilha expandida ou no menu da bandeja.
  Posição (flutuante/notch), distância do topo, tamanho, cor de destaque (capa do álbum ou fixa),
  intensidade do brilho, cor automática (a pílula fica branca sobre fundos escuros), reduzir movimento, módulos ativos, atalho e iniciar com o Windows.
  As configurações ficam em `%APPDATA%\Ilha\settings.json`.

## IA (chat + memória)

Em Configurações → IA:

1. **Chave da API da Anthropic** (console.anthropic.com). Ela vai direto para o
   **Gerenciador de Credenciais do Windows** (procure "Ilha" em Credenciais do Windows); não fica em
   arquivo e o frontend não consegue lê-la de volta.
2. **Modelo** (Opus 5.5 por padrão) e **raciocínio** (rápido, equilibrado ou profundo).
3. **Cofre do Obsidian**: a pasta do cofre. Na primeira conversa a Ilha cria:

```
IA/Memória/
  Perfil.md          quem você é, preferências (vai inteiro no contexto de toda conversa)
  Projetos/<Nome>.md uma nota por projeto
  Diário/AAAA-MM-DD.md
```

O Claude consulta a memória antes de responder sobre você ou seus projetos e anota o que for
duradouro, ligando notas com `[[links]]`. A busca é por texto e #tag (embeddings ficam para depois).

**Segurança.** Cada ferramenta declara um nível de permissão por chamada: ações seguras rodam
direto (buscar, ler, acrescentar numa nota); ações sensíveis (substituir uma nota existente)
mostram um cartão de confirmação na própria ilha e só rodam se você permitir (sem resposta em 2
minutos conta como negado). As gravações ficam presas a `IA/Memória/` e nenhum caminho sai do
cofre. Toda chamada de ferramenta vai para `%APPDATA%\Ilha\actions.log` (uma linha JSON por ação,
com data, entrada, nível, decisão e resultado); o botão "Log de ações" abre o arquivo.

**Por que o agente roda em Rust.** O loop do chat (chamada à API, streaming, execução das
ferramentas) fica no processo nativo, não no webview: a chave nunca chega ao JavaScript, e
permissão e log ficam num único ponto que a interface não consegue contornar. O streaming chega à
ilha por um `Channel` do Tauri. Como não existe SDK oficial da Anthropic para Rust, a chamada é
HTTP + SSE direto (`src-tauri/src/ai/anthropic.rs`), atrás de um trait `Provider`
(`ai/provider.rs`) para outros provedores entrarem depois. Os pedidos usam o fallback do servidor
(`fallbacks: "default"`): se o modelo recusar por política, a API tenta outro modelo na mesma chamada.

## Ferramentas da IA (Fase 3)

Ligue e desligue cada grupo em Configurações → Ferramentas da IA. Desligar um grupo também esconde
as ferramentas dele do modelo.

| Grupo | Ferramentas | Nível |
|---|---|---|
| Memória | buscar, ler, listar, anotar | seguro; substituir nota pede confirmação |
| Controle do PC | abrir app, abrir pasta/arquivo/link, listar e focar janelas, volume | seguro |
| | abrir executável/script, PowerShell, mover, mandar para a Lixeira | **pede confirmação** |
| Mídia | o que está tocando, play/pause, próxima, anterior | seguro (segue o módulo Música) |
| Claude Code | listar sessões, enviar prompt, abrir sessão nova | listar é seguro; enviar **pede confirmação** |
| MCP | tudo o que os servidores configurados oferecem | **toda chamada pede confirmação** |

**Apps.** `open_app` procura o nome nos atalhos do Menu Iniciar. Para nomes próprios, defina
apelidos em Configurações → Ferramentas da IA → Apps (`{"softexpert": "https://…"}`).

**Claude Code.** A Navi não tenta entender os seus projetos: ela lê as sessões em
`~/.claude/projects` (CLI, VS Code e app desktop), escolhe a certa pelo título e pela pasta e
manda o pedido com `claude -p --resume <sessão>` na pasta do projeto, em segundo plano. Quando a
sessão termina, a ilha mostra um aviso com o começo da resposta. As permissões da sessão vêm de
Configurações (só planejar, só ler ou editar arquivos; o padrão é editar arquivos). Comandos de
terminal que a sessão não tenha liberados ficam negados, porque não há ninguém para aprovar.
Se a mesma sessão estiver aberta no VS Code ou no app, recarregue-a para ver a troca nova.

**MCP.** Cliente stdio no mesmo formato do Claude Desktop, em Configurações → Ferramentas da IA →
Servidores MCP. As ferramentas aparecem para o modelo como `mcp__<servidor>__<ferramenta>`.
É por aqui que entram **Slack**, **SoftExpert** e afins, sem código novo na Navi: basta configurar
o servidor MCP correspondente.

```json
{
  "slack": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-slack"], "env": { "SLACK_BOT_TOKEN": "xoxb-…", "SLACK_TEAM_ID": "T…" } }
}
```

> Tokens no `env` ficam no `settings.json`, em texto. Prefira servidores que leem a chave de
> variáveis de ambiente do usuário ou do Gerenciador de Credenciais.

**Criar uma ferramenta.** Num arquivo Rust do módulo, exporte `pub const TOOLS: &[Tool]` (veja
`pc.rs`) e acrescente o grupo em `MODULES` em `ai/tools.rs`. Confirmação e log valem
automaticamente.

## Como funciona

**Janela.** Uma janela transparente de tamanho fixo (800×560) no topo central que **nunca é
redimensionada**, para que as animações de mola nunca sejam cortadas. Ela ignora o mouse por
padrão (click-through). Uma thread em Rust lê a posição do cursor a 60 Hz e compara com o
retângulo da pílula, informado pelo frontend; só quando o cursor está sobre a pílula a janela
passa a receber cliques (`src-tauri/src/island.rs`).

**Morph.** Um único `motion.div` preto anima `width`, `height` e `borderRadius` com mola
(`visualDuration` + `bounce`). O conteúdo de cada estado é desenhado no tamanho final e
revelado pela pílula enquanto ela cresce, com fade + blur na troca (`src/island/Island.tsx`).

**Mídia.** Via Windows SMTC (funciona com Spotify e qualquer player que apareça no controle de
mídia do Windows), orientada a eventos: o Rust só emite `media://state` quando algo muda. A
capa vai para o frontend como bytes; a cor dominante é extraída num canvas
(`src-tauri/src/media.rs`, `src/modules/media/store.ts`).

```
src/
  island/        Island.tsx (pílula e estados), activities.ts (fila de Live Activities)
  modules/       um diretório por módulo + index.ts (registro)
  settings/      store.ts (configurações compartilhadas), SettingsWindow.tsx
  lib/           store mínima, componentes de UI
src-tauri/src/
  island.rs      posicionamento, hit-test do cursor, detecção de tela cheia
  media.rs       SMTC
  audio.rs       volume do sistema
  system.rs      CPU/RAM, bateria, brilho, autostart
  notifications.rs, settings.rs, shortcut.rs
  secrets.rs     Gerenciador de Credenciais do Windows
  obsidian.rs    memória no cofre
  pc.rs          controle do PC
  claude_code.rs sessões do Claude Code
  mcp.rs         cliente MCP (stdio)
  ai/            loop do chat, provider Anthropic, registro de ferramentas (permissão + log)
```

## Criar um módulo

1. Crie `src/modules/<nome>/index.tsx` exportando um `IslandModule`:

```tsx
import { Star } from "lucide-react";
import type { IslandModule } from "../types";
import { showActivity } from "../../island/activities";

function ExemploTab() {
  return <div className="grid h-full place-items-center text-white/60">Olá da ilha</div>;
}

export const exemploModule: IslandModule = {
  id: "exemplo",
  label: "Exemplo",
  icon: Star,
  Tab: ExemploTab,
  height: 160, // altura da aba; a ilha faz o morph entre abas de alturas diferentes
  start() {
    // roda uma vez na janela da ilha: listeners, polling, etc.
    setTimeout(
      () => showActivity({ id: "exemplo", width: 260, height: 44, durationMs: 3000, content: <span>Oi!</span> }),
      5000,
    );
  },
};
```

2. Adicione-o à lista em `src/modules/index.ts`. Ele aparece como aba na ilha e com um
   interruptor em Configurações → Módulos.

3. Para dar uma ferramenta ao Claude, veja "Criar uma ferramenta" acima.

4. Se precisar de algo nativo, crie um `#[tauri::command]` num arquivo em `src-tauri/src/`,
   registre-o em `generate_handler!` no `lib.rs` e chame com `invoke` no frontend.
   Para eventos contínuos, emita do Rust com `app.emit("modulo://evento", payload)` e
   escute com `listen` no `start()`.

## Roadmap

- [x] Fase 1 — redesign da ilha, morph com mola, estados, Live Activities, música via SMTC, configurações
- [x] Fase 2 — chat com Claude (streaming + tool calling), memória no Obsidian, permissões e log
- [x] Fase 3 — registro de ferramentas por módulo, cliente MCP, controle do PC com confirmação
- [x] Fase 4 — orquestração do Claude Code, mídia pela IA, Slack/SoftExpert via MCP, nome Navi
- [ ] Depois — Spotify Web API (buscar e tocar uma música específica; precisa de um app OAuth no
  Spotify), instalador MSIX (libera as notificações), busca por embeddings na memória,
  visualizador com áudio real

## Limitações conhecidas

- **Notificações**: o Windows normalmente só libera o acesso às notificações para apps
  empacotados (MSIX); em builds de desenvolvimento o acesso costuma ser negado.
- **Capa do álbum**: depende do player. Spotify e navegadores enviam; o Media Player do
  Windows não envia capa de arquivos locais.
- **Visualizador**: é animado, não reage ao áudio real.

## Licença

MIT. Mantém o aviso de copyright original do Pillar em [LICENSE](LICENSE).
