//! PC control tools. Opening things and reading state is safe; anything that runs code or
//! changes files is sensitive and waits for confirmation on the island.

use crate::ai::tools::{arg, Level, Tool};
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE, SW_SHOWNORMAL,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_OUTPUT: usize = 6000;
const EXECUTABLE: &[&str] = &["exe", "bat", "cmd", "com", "ps1", "vbs", "js", "msi", "scr", "lnk", "reg"];

pub(crate) fn shell_open(target: &str) -> Result<String, String> {
    let result = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
    if result.0 as isize > 32 {
        Ok(format!("Aberto: {target}"))
    } else {
        Err(format!("Não consegui abrir {target} (erro {})", result.0 as isize))
    }
}

fn start_menu_dirs() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"))
        .collect()
}

fn shortcuts(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            shortcuts(&path, out);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            out.push(path);
        }
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// User-defined aliases (`settings.apps`, name → path/URL/command) first, then Start Menu shortcuts.
fn find_app(name: &str) -> Option<String> {
    let wanted = name.trim().to_lowercase();
    if let Some(apps) = crate::settings::read()["apps"].as_object() {
        if let Some((_, target)) = apps.iter().find(|(k, _)| k.to_lowercase() == wanted) {
            return target.as_str().map(str::to_owned);
        }
    }
    let mut links = Vec::new();
    start_menu_dirs().iter().for_each(|d| shortcuts(d, &mut links));
    let exact = links.iter().find(|p| stem(p).to_lowercase() == wanted);
    let partial = || links.iter().filter(|p| stem(p).to_lowercase().contains(&wanted)).min_by_key(|p| stem(p).len());
    exact.or_else(partial).map(|p| p.to_string_lossy().into_owned())
}

fn open_app(name: &str) -> Result<String, String> {
    let target = find_app(name).ok_or_else(|| format!("Não encontrei o app \"{name}\" no Menu Iniciar nem em Configurações → Avançado → Apps."))?;
    shell_open(&target)
}

fn is_executable(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| EXECUTABLE.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn is_web(target: &str) -> bool {
    target.starts_with("https://") || target.starts_with("http://")
}

fn windows() -> Vec<(HWND, String)> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<(HWND, String)>);
        if IsWindowVisible(hwnd).as_bool() {
            let len = GetWindowTextLengthW(hwnd);
            if len > 0 {
                let mut buf = vec![0u16; len as usize + 1];
                let n = GetWindowTextW(hwnd, &mut buf);
                list.push((hwnd, String::from_utf16_lossy(&buf[..n as usize])));
            }
        }
        true.into()
    }
    let mut list: Vec<(HWND, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list.retain(|(_, title)| !matches!(title.as_str(), "Program Manager" | "Navi" | "Navi — Configurações"));
    list
}

fn list_windows() -> Result<String, String> {
    Ok(windows().into_iter().map(|(_, t)| format!("- {t}")).collect::<Vec<_>>().join("\n"))
}

fn focus_window(title: &str) -> Result<String, String> {
    let wanted = title.to_lowercase();
    let (hwnd, found) = windows()
        .into_iter()
        .find(|(_, t)| t.to_lowercase().contains(&wanted))
        .ok_or_else(|| format!("Nenhuma janela com \"{title}\" no título."))?;
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(format!("Janela em foco: {found}"))
}

fn truncate(text: String) -> String {
    if text.chars().count() <= MAX_OUTPUT {
        return text;
    }
    text.chars().take(MAX_OUTPUT).collect::<String>() + "\n… (saída cortada)"
}

/// Runs PowerShell hidden, with a timeout; extra env vars carry data so it is never spliced into code.
pub(crate) fn powershell(script: &str, env: &[(&str, &str)]) -> Result<String, String> {
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "-"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().ok_or("stdin indisponível")?;
        // UTF-8 output, so accents in results survive.
        let full = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8\n{script}\n");
        stdin.write_all(full.as_bytes()).map_err(|e| e.to_string())?;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let output = match rx.recv_timeout(COMMAND_TIMEOUT) {
        Ok(result) => result.map_err(|e| e.to_string())?,
        Err(_) => {
            let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(CREATE_NO_WINDOW).status();
            return Err(format!("O comando passou de {}s e foi encerrado.", COMMAND_TIMEOUT.as_secs()));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let text = match (stdout.is_empty(), stderr.is_empty()) {
        (_, true) => stdout,
        (true, false) => stderr,
        (false, false) => format!("{stdout}\n[stderr]\n{stderr}"),
    };
    let text = truncate(if text.is_empty() { "(sem saída)".into() } else { text });
    if output.status.success() { Ok(text) } else { Err(format!("Código {}: {text}", output.status.code().unwrap_or(-1))) }
}

fn existing(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("Use um caminho absoluto.".into());
    }
    if !path.exists() {
        return Err(format!("{} não existe.", path.display()));
    }
    Ok(path)
}

fn move_path(from: &str, to: &str) -> Result<String, String> {
    let from = existing(from)?;
    let mut to = PathBuf::from(to);
    if !to.is_absolute() {
        return Err("Use um caminho absoluto no destino.".into());
    }
    if to.is_dir() {
        to = to.join(from.file_name().ok_or("Origem sem nome")?);
    }
    if to.exists() {
        return Err(format!("{} já existe; não vou sobrescrever.", to.display()));
    }
    std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
    Ok(format!("Movido para {}", to.display()))
}

fn delete_path(path: &str) -> Result<String, String> {
    let path = existing(path)?;
    let method = if path.is_dir() { "DeleteDirectory" } else { "DeleteFile" };
    powershell(
        &format!("Add-Type -AssemblyName Microsoft.VisualBasic\n[Microsoft.VisualBasic.FileIO.FileSystem]::{method}($env:ILHA_PATH, 'OnlyErrorDialogs', 'SendToRecycleBin')"),
        &[("ILHA_PATH", &path.to_string_lossy())],
    )?;
    Ok(format!("{} foi para a Lixeira.", path.display()))
}

fn str_schema(fields: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> =
        fields.iter().map(|(k, d)| (k.to_string(), json!({ "type": "string", "description": d }))).collect();
    let required: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "open_app",
        description: "Abre um aplicativo pelo nome (atalhos do Menu Iniciar ou apelidos definidos pelo usuário). Ex.: Spotify, Visual Studio Code, Obsidian.",
        schema: || str_schema(&[("name", "Nome do app")]),
        level: |_| Level::Safe,
        describe: |i| format!("Abrindo {}", i["name"].as_str().unwrap_or_default()),
        run: |i| open_app(arg(i, "name")?),
    },
    Tool {
        name: "open_path",
        description: "Abre uma pasta, um arquivo no app padrão ou um link http(s). Abrir executáveis e scripts pede confirmação.",
        schema: || str_schema(&[("target", "Caminho absoluto ou URL")]),
        level: |i| {
            let t = i["target"].as_str().unwrap_or_default();
            if is_web(t) || !is_executable(t) { Level::Safe } else { Level::Sensitive }
        },
        describe: |i| format!("Abrindo {}", i["target"].as_str().unwrap_or_default()),
        run: |i| {
            let target = arg(i, "target")?;
            if !is_web(target) {
                existing(target)?;
            }
            shell_open(target)
        },
    },
    Tool {
        name: "list_windows",
        description: "Lista os títulos das janelas abertas.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| Level::Safe,
        describe: |_| "Vendo as janelas abertas".into(),
        run: |_| list_windows(),
    },
    Tool {
        name: "focus_window",
        description: "Traz para frente a primeira janela cujo título contém o texto dado.",
        schema: || str_schema(&[("title", "Parte do título da janela")]),
        level: |_| Level::Safe,
        describe: |i| format!("Focando \"{}\"", i["title"].as_str().unwrap_or_default()),
        run: |i| focus_window(arg(i, "title")?),
    },
    Tool {
        name: "set_volume",
        description: "Ajusta o volume do sistema (0 a 100) ou alterna o mudo.",
        schema: || json!({
            "type": "object",
            "properties": {
                "level": { "type": "integer", "minimum": 0, "maximum": 100 },
                "toggle_mute": { "type": "boolean" },
            },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| match i["level"].as_u64() {
            Some(l) => format!("Volume em {l}%"),
            None => "Alternando o mudo".into(),
        },
        run: |i| {
            if let Some(level) = i["level"].as_u64() {
                crate::audio::set_volume(level.min(100) as u32)?;
                Ok(format!("Volume em {}%", level.min(100)))
            } else if i["toggle_mute"].as_bool() == Some(true) {
                let muted = crate::audio::toggle_mute()?;
                Ok(if muted { "Mudo".into() } else { "Som ativado".into() })
            } else {
                let v = crate::audio::get_volume()?;
                Ok(serde_json::to_string(&v).unwrap_or_default())
            }
        },
    },
    Tool {
        name: "run_powershell",
        description: "Executa um script do PowerShell e retorna a saída (até 60 s). Sempre pede confirmação ao usuário. Prefira comandos só de leitura e explique o que o comando faz.",
        schema: || str_schema(&[("command", "Script do PowerShell")]),
        level: |_| Level::Sensitive,
        describe: |_| "Executar comando no PowerShell".into(),
        run: |i| powershell(arg(i, "command")?, &[]),
    },
    Tool {
        name: "move_path",
        description: "Move ou renomeia um arquivo ou pasta (caminhos absolutos). Não sobrescreve. Pede confirmação.",
        schema: || str_schema(&[("from", "Caminho de origem"), ("to", "Destino (pasta ou novo caminho)")]),
        level: |_| Level::Sensitive,
        describe: |i| format!("Mover {} → {}", i["from"].as_str().unwrap_or_default(), i["to"].as_str().unwrap_or_default()),
        run: |i| move_path(arg(i, "from")?, arg(i, "to")?),
    },
    Tool {
        name: "delete_path",
        description: "Manda um arquivo ou pasta para a Lixeira (recuperável). Pede confirmação.",
        schema: || str_schema(&[("path", "Caminho absoluto")]),
        level: |_| Level::Sensitive,
        describe: |i| format!("Mandar {} para a Lixeira", i["path"].as_str().unwrap_or_default()),
        run: |i| delete_path(arg(i, "path")?),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_detection() {
        assert!(is_executable(r"C:\x\setup.EXE"));
        assert!(is_executable(r"C:\x\a.ps1"));
        assert!(!is_executable(r"C:\x\nota.md"));
        assert!(!is_executable(r"C:\x\pasta"));
    }

    #[test]
    fn powershell_env_is_data() {
        let out = powershell("Write-Output $env:ILHA_T", &[("ILHA_T", "a; Remove-Item x")]).unwrap();
        assert_eq!(out, "a; Remove-Item x");
    }

    #[test]
    fn move_refuses_overwrite() {
        let dir = std::env::temp_dir().join("ilha-pc-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert!(move_path(&a.to_string_lossy(), &b.to_string_lossy()).is_err());
        assert!(move_path(&a.to_string_lossy(), &dir.join("c.txt").to_string_lossy()).is_ok());
        assert!(move_path("rel.txt", &b.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
