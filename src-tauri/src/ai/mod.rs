//! Chat with tool calling. The agent loop runs here, in Rust, so the API key never reaches
//! the webview and every tool call goes through the permission check and the action log.

mod anthropic;
pub(crate) mod cost;
pub(crate) mod provider;
pub(crate) mod tools;

use crate::{obsidian, secrets, settings};
use anthropic::Anthropic;
use provider::{Provider, Stop};
use serde::Serialize;
use serde_json::Value;
use std::sync::Mutex;
use tauri::ipc::Channel;
use tokio::task::AbortHandle;
use windows::Win32::System::SystemInformation::GetLocalTime;

const DEFAULT_MODEL: &str = "claude-opus-5-5";
const DEFAULT_EFFORT: &str = "medium";
const MAX_STEPS: usize = 24;

const BASE_PROMPT: &str = "Você é a Navi, assistente que vive numa Dynamic Island no topo da tela do Windows do usuário. \
Responda em português do Brasil, de forma curta e direta: a resposta aparece numa área pequena. \
Use texto simples; evite títulos e tabelas em Markdown. Listas curtas com \"-\" e **negrito** pontual são ok.";

const MEMORY_PROMPT: &str = "Memória de longo prazo (cofre do Obsidian do usuário):
- IA/Memória/Perfil.md: quem é o usuário, preferências e contexto pessoal.
- IA/Memória/Projetos/<Nome>.md: uma nota por projeto (objetivo, decisões, próximos passos).
- IA/Memória/Diário/AAAA-MM-DD.md: registro do dia.
Consulte a memória (memory_search, memory_read) antes de responder sobre o usuário ou os projetos dele. \
Quando aprender algo duradouro (uma preferência, um fato, uma decisão de projeto), registre com memory_write no lugar certo, \
ligando notas com [[links]] (ex.: o diário cita [[Projetos/Navi]]). Prefira append; use overwrite só para reorganizar uma nota. \
Nunca grave senhas, chaves ou tokens. Não precisa anunciar cada consulta à memória.";

const TOOLS_PROMPT: &str = "Você também controla o PC (abrir apps, pastas e links, janelas, volume, PowerShell, mover e apagar arquivos) e orquestra as sessões do Claude Code do usuário. Quando o pedido for trabalho num projeto de código, não tente resolver sozinha: use claude_sessions para achar a sessão certa (pelo título e pela pasta) e envie um prompt claro com claude_send_prompt; quem entende e mexe no projeto é aquela sessão. Se não houver sessão adequada, ofereça claude_new_session na pasta do projeto. Quando outra sessão é quem sabe responder (dados do projeto dela, consultas pelo MCP dela, como os chamados do GLPI na sessão do projeto mcp-se), use claude_ask: a resposta vai direto para o usuário, sem você reescrever. Também lê e cria eventos no Google Agenda do usuário (calendar_events, calendar_create_event); antes de marcar algo, confira a agenda para evitar conflito. Lê o Gmail do usuário (gmail_search com a sintaxe de busca do Gmail, gmail_read para o conteúdo) para resumir e-mails; não envia nem apaga e-mails. Quando o usuário pedir para lembrar de algo ou anotar uma tarefa, use tasks_add (aba Tarefas). Quando pedirem os apontamentos (de hoje ou de um dia), chame work_log e escreva no padrão que ele devolve, agrupando por projeto; se o WhatsApp estiver ligado, chame também whatsapp_day do mesmo dia e, depois dos apontamentos, liste em \"Possíveis esquecidos\" o trabalho que aparece nas conversas e não está nas sessões nem nos commits. No Spotify do usuário (Premium), toca e enfileira músicas (spotify_search, spotify_play, spotify_queue), curte a atual (spotify_like), monta filas e playlists por humor a partir das curtidas dele (spotify_liked_tracks filtrando pelos artistas do gênero; o gosto dele está em IA/Memória/Música/Gosto musical.md), sugere curtidas esquecidas (spotify_rediscover) e artistas novos (spotify_similar_artists, filtrando pelo gosto dele). Prefira o acervo dele a buscas genéricas. Ações sensíveis mostram um cartão de confirmação ao usuário; não peça confirmação de novo no texto.";

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AiEvent {
    Text { text: String },
    Tool { label: String },
    Confirm { id: u64, title: String, detail: String },
    ConfirmResolved { id: u64 },
}

static HISTORY: Mutex<Vec<Value>> = Mutex::new(Vec::new());
/// Built once per conversation: thinking blocks are bound to the system prompt they were made
/// with, so a changed prompt (new profile, vault, date) would make the API reject the history.
static SYSTEM: Mutex<Option<String>> = Mutex::new(None);
static RUNNING: Mutex<Option<AbortHandle>> = Mutex::new(None);

const WEEKDAYS: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];

pub(crate) fn local_timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn system_prompt() -> String {
    let t = unsafe { GetLocalTime() };
    // Date only, so the prompt (and the cached prefix) stays stable through the day.
    let today = format!(
        "Hoje é {}, {:04}-{:02}-{:02}. Fuso horário do usuário: UTC{}.",
        WEEKDAYS[t.wDayOfWeek as usize % 7],
        t.wYear,
        t.wMonth,
        t.wDay,
        crate::google::utc_offset()
    );
    let memory = match obsidian::vault() {
        Ok(vault) => {
            obsidian::ensure_structure(&vault);
            format!("{MEMORY_PROMPT}\n\n<perfil>\n{}\n</perfil>", obsidian::profile(&vault))
        }
        Err(e) => format!(
            "Memória: indisponível ({e}). Se o usuário pedir para lembrar de algo, explique que é preciso escolher o cofre do Obsidian em Configurações → IA."
        ),
    };
    format!("{BASE_PROMPT}\n\n{memory}\n\n{TOOLS_PROMPT}\n\n{today}")
}

async fn run(text: String, events: Channel<AiEvent>) -> Result<(), String> {
    let settings = settings::read();
    let key = secrets::get(secrets::ANTHROPIC_KEY)
        .ok_or("Adicione sua chave da API da Anthropic em Configurações → IA.")?;
    let provider = Anthropic::new(
        key,
        settings::get_str(&settings, "aiModel").unwrap_or(DEFAULT_MODEL).to_owned(),
        settings::get_str(&settings, "aiEffort").unwrap_or(DEFAULT_EFFORT).to_owned(),
    );
    // Work on a copy: a failed or cancelled request leaves the saved conversation untouched.
    let mut history = HISTORY.lock().unwrap().clone();
    history.push(provider.user_message(&text));

    if let Some(reply) = relay(&text, &events).await {
        history.push(provider.assistant_message(&reply?));
        *HISTORY.lock().unwrap() = history;
        return Ok(());
    }

    let system = SYSTEM.lock().unwrap().get_or_insert_with(system_prompt).clone();
    let specs = tools::specs();
    let on_text = |t: &str| {
        let _ = events.send(AiEvent::Text { text: t.to_owned() });
    };

    for _ in 0..MAX_STEPS {
        let turn = provider.turn(&system, &specs, &history, &on_text).await?;
        match turn.stop {
            Stop::Refusal => return Err("O Claude recusou esse pedido.".into()),
            Stop::MaxTokens => return Err("A resposta ficou longa demais e foi cortada.".into()),
            Stop::Done | Stop::ToolUse => {}
        }
        history.push(turn.message);
        if turn.calls.is_empty() {
            *HISTORY.lock().unwrap() = history;
            return Ok(());
        }
        let verbatim = turn.calls.iter().all(|c| tools::VERBATIM.contains(&c.name.as_str()));
        let mut results = Vec::new();
        for call in turn.calls {
            results.push(tools::execute(call, &events).await);
        }
        let reply = (verbatim && results.iter().all(|r| !r.is_error)).then(|| results.iter().map(|r| r.content.as_str()).collect::<Vec<_>>().join("

"));
        history.push(provider.tool_results(results));
        if let Some(reply) = reply {
            on_text(&reply);
            history.push(provider.assistant_message(&reply));
            *HISTORY.lock().unwrap() = history;
            return Ok(());
        }
    }
    Err("A tarefa precisou de etapas demais e foi interrompida.".into())
}

/// `@name pedido` goes straight to the Claude Code session matching `name`, without the model.
async fn relay(text: &str, events: &Channel<AiEvent>) -> Option<Result<String, String>> {
    let (name, prompt) = text.strip_prefix('@')?.split_once(char::is_whitespace)?;
    let prompt = prompt.trim().to_owned();
    if name.is_empty() || prompt.is_empty() || !tools::enabled("claudeCode") {
        return None;
    }
    let session = match crate::claude_code::by_name(name) {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    let _ = events.send(AiEvent::Tool { label: format!("Perguntando a \"{}\"", session.title) });
    let reply = tauri::async_runtime::spawn_blocking(move || crate::claude_code::ask(&session, &prompt))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    if let Ok(text) = &reply {
        let _ = events.send(AiEvent::Text { text: text.clone() });
    }
    Some(reply)
}

/// Streams the reply through `on_event`; resolves when the turn is complete.
#[tauri::command]
pub async fn ai_send(text: String, on_event: Channel<AiEvent>) -> Result<(), String> {
    let task = {
        let mut running = RUNNING.lock().unwrap();
        if running.as_ref().is_some_and(|h| !h.is_finished()) {
            return Err("Aguarde a resposta atual terminar.".into());
        }
        let task = tokio::spawn(run(text, on_event));
        *running = Some(task.abort_handle());
        task
    };
    let result = task.await;
    tools::clear_pending();
    match result {
        Ok(outcome) => outcome,
        Err(e) if e.is_cancelled() => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub fn ai_cancel() {
    if let Some(handle) = RUNNING.lock().unwrap().take() {
        handle.abort();
    }
}

#[tauri::command]
pub fn ai_reset() {
    ai_cancel();
    HISTORY.lock().unwrap().clear();
    SYSTEM.lock().unwrap().take();
}

#[tauri::command]
pub fn ai_confirm(id: u64, allow: bool) {
    tools::answer(id, allow);
}

#[tauri::command]
pub fn open_action_log() -> Result<(), String> {
    let path = tools::log_path();
    if !path.exists() {
        std::fs::create_dir_all(settings::data_dir()).map_err(|e| e.to_string())?;
        std::fs::write(&path, "").map_err(|e| e.to_string())?;
    }
    std::process::Command::new("notepad.exe").arg(&path).spawn().map_err(|e| e.to_string())?;
    Ok(())
}
