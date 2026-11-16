//! Reminder cards: things the user keeps having to remember. Stored in `%APPDATA%\Ilha\tasks.json`
//! and shared by the Tarefas tab and the AI.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

use crate::ai::tools::{arg, opt, Level, Tool};

static APP: OnceLock<AppHandle> = OnceLock::new();

#[derive(Serialize, Deserialize, Clone)]
pub struct Task {
    id: u64,
    title: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    done: bool,
    created: u64,
}

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

fn path() -> std::path::PathBuf {
    crate::settings::data_dir().join("tasks.json")
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn load() -> Vec<Task> {
    std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(tasks: &[Task]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(tasks).map_err(|e| e.to_string())?;
    let tmp = path().with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path()).map_err(|e| e.to_string())?;
    if let Some(app) = APP.get() {
        let _ = app.emit("tasks://changed", tasks);
    }
    Ok(())
}

#[tauri::command]
pub fn tasks_load() -> Vec<Task> {
    load()
}

#[tauri::command]
pub fn tasks_save(tasks: Vec<Task>) -> Result<(), String> {
    save(&tasks)
}

fn find<'a>(tasks: &'a mut [Task], query: &str) -> Result<&'a mut Task, String> {
    let q = query.to_lowercase();
    let mut hits = tasks.iter_mut().filter(|t| t.title.to_lowercase().contains(&q));
    let first = hits.next().ok_or_else(|| format!("Nenhuma tarefa com \"{query}\""))?;
    if hits.next().is_some() {
        return Err(format!("Mais de uma tarefa contém \"{query}\"; seja mais específico"));
    }
    Ok(first)
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "tasks_list",
        description: "Lista os cards de tarefas/lembretes do usuário (aba Tarefas da Navi), pendentes e concluídos.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| Level::Safe,
        describe: |_| "Lendo as tarefas".into(),
        run: |_| {
            let tasks = load();
            if tasks.is_empty() {
                return Ok("Nenhuma tarefa.".into());
            }
            Ok(tasks
                .iter()
                .map(|t| format!("- [{}] {}{}", if t.done { "x" } else { " " }, t.title, if t.note.is_empty() { String::new() } else { format!(" — {}", t.note) }))
                .collect::<Vec<_>>()
                .join("\n"))
        },
    },
    Tool {
        name: "tasks_add",
        description: "Cria um card na aba Tarefas para o usuário não esquecer de algo.",
        schema: || json!({
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "Curto, no imperativo" },
                "note": { "type": "string", "description": "Detalhes opcionais" },
            },
            "required": ["title"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Anotando \"{}\"", i["title"].as_str().unwrap_or("?")),
        run: |input| {
            let mut tasks = load();
            let title = arg(input, "title")?.trim().to_owned();
            tasks.insert(0, Task { id: now_ms(), title: title.clone(), note: opt(input, "note").unwrap_or("").to_owned(), color: String::new(), done: false, created: now_ms() });
            save(&tasks)?;
            Ok(format!("Tarefa criada: {title}"))
        },
    },
    Tool {
        name: "tasks_done",
        description: "Marca uma tarefa como concluída (ou reabre com done=false), achando pelo trecho do título.",
        schema: || json!({
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "Trecho do título" },
                "done": { "type": "boolean" },
            },
            "required": ["title"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Marcando \"{}\"", i["title"].as_str().unwrap_or("?")),
        run: |input| {
            let mut tasks = load();
            let done = input["done"].as_bool().unwrap_or(true);
            let task = find(&mut tasks, arg(input, "title")?)?;
            task.done = done;
            let title = task.title.clone();
            save(&tasks)?;
            Ok(format!("{} {title}", if done { "Concluída:" } else { "Reaberta:" }))
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn task(title: &str) -> Task {
        Task { id: 1, title: title.into(), note: String::new(), color: String::new(), done: false, created: 0 }
    }

    #[test]
    fn find_by_unique_fragment() {
        let mut tasks = vec![task("Pagar boleto da internet"), task("Renovar certificado A1")];
        assert_eq!(find(&mut tasks, "boleto").unwrap().title, "Pagar boleto da internet");
        assert!(find(&mut tasks, "a").is_err());
        assert!(find(&mut tasks, "xyz").is_err());
    }

    #[test]
    fn old_files_without_optional_fields_load() {
        let t: Vec<Task> = serde_json::from_value(serde_json::json!([{"id": 1, "title": "x", "created": 0}])).unwrap();
        assert_eq!(t[0].title, "x");
    }
}
