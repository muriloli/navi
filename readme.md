# Ilha — Dynamic Island para Windows

Uma pílula preta no topo da tela que se transforma com física de mola: compacta quando ociosa,
expandida no hover e com Live Activities para eventos rápidos (troca de música, volume,
notificações, fim do timer).

Feita com Tauri 2 + React 18 + TypeScript + Tailwind + Rust. Baseada no
[Pillar](https://github.com/warpirate/pillar-dynamic-island-for-windows) (MIT).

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
- **Chat com o Claude**: aba IA, ou `Ctrl+Alt+Space` de qualquer lugar. Enter envia, Shift+Enter quebra
  linha, Esc fecha.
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
cofre. Toda chamada de ferramenta vai para `%APPDATA%\Ilhactions.log` (uma linha JSON por ação,
com data, entrada, nível, decisão e resultado); o botão "Log de ações" abre o arquivo.

**Por que o agente roda em Rust.** O loop do chat (chamada à API, streaming, execução das
ferramentas) fica no processo nativo, não no webview: a chave nunca chega ao JavaScript, e
permissão e log ficam num único ponto que a interface não consegue contornar. O streaming chega à
ilha por um `Channel` do Tauri. Como não existe SDK oficial da Anthropic para Rust, a chamada é
HTTP + SSE direto (`src-tauri/src/ai/anthropic.rs`), atrás de um trait `Provider`
(`ai/provider.rs`) para outros provedores entrarem depois. Os pedidos usam o fallback do servidor
(`fallbacks: "default"`): se o modelo recusar por política, a API tenta outro modelo na mesma chamada.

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
  ai/            loop do chat, provider Anthropic, ferramentas (permissão + log)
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

3. Para dar uma ferramenta ao Claude, acrescente um `Tool` em `src-tauri/src/ai/tools.rs`: nome,
   descrição, JSON Schema, `level` (seguro ou sensível, decidido por chamada) e `run`. A confirmação
   na ilha e o log valem automaticamente para ela.

4. Se precisar de algo nativo, crie um `#[tauri::command]` num arquivo em `src-tauri/src/`,
   registre-o em `generate_handler!` no `lib.rs` e chame com `invoke` no frontend.
   Para eventos contínuos, emita do Rust com `app.emit("modulo://evento", payload)` e
   escute com `listen` no `start()`.

## Roadmap

- [x] Fase 1 — redesign da ilha, morph com mola, estados, Live Activities, música via SMTC, configurações
- [ ] Fase 2 — chat com Claude (streaming + tool calling) e memória no Obsidian *(implementada, em teste)*
- [ ] Fase 3 — tool registry, permissões e log, cliente MCP, controle do PC
- [ ] Fase 4 — integrações (Claude Code, Slack, SoftExpert…)

## Limitações conhecidas

- **Notificações**: o Windows normalmente só libera o acesso às notificações para apps
  empacotados (MSIX); em builds de desenvolvimento o acesso costuma ser negado.
- **Capa do álbum**: depende do player. Spotify e navegadores enviam; o Media Player do
  Windows não envia capa de arquivos locais.
- **Visualizador**: é animado, não reage ao áudio real.

## Licença

MIT. Mantém o aviso de copyright original do Pillar em [LICENSE](LICENSE).
