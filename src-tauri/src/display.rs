//! Display profiles: a brightness (gamma) and contrast curve applied to the primary display
//! through its gamma ramp. The curve comes from the profile picked in the "Tela" tab, or from
//! the profile tied to the foreground app (setting `displayByApp`), which wins while that app
//! is focused. Leaving a profile puts back the ramp that was there before.

use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};

const POLL: Duration = Duration::from_millis(400);

/// Red, green and blue tables of 256 entries each, as the GDI gamma ramp calls want them.
type Ramp = [u16; 768];

#[derive(Clone, PartialEq)]
struct Profile {
    id: String,
    gamma: f64,
    contrast: f64,
}

#[derive(Clone, PartialEq, Default)]
struct Config {
    profiles: Vec<Profile>,
    /// Profile picked by hand; empty means the original picture.
    manual: String,
    /// Lowercase process name without `.exe` → profile id.
    by_app: Vec<(String, String)>,
}

/// What is driving the display right now, for the "Tela" tab.
#[derive(Clone, PartialEq, Default, Serialize)]
pub struct Active {
    /// Profile in effect; empty for the original picture.
    profile: String,
    /// The app whose rule picked it, when it was not picked by hand.
    app: Option<String>,
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
/// Bumped whenever `CONFIG` changes, so the watcher re-evaluates without diffing it.
static VERSION: AtomicU64 = AtomicU64::new(0);
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// The curve currently on the display (gamma, contrast); `None` while the original ramp is in place.
static APPLIED: Mutex<Option<(f64, f64)>> = Mutex::new(None);
/// The ramp found before the first profile was applied.
static ORIGINAL: Mutex<Option<Ramp>> = Mutex::new(None);

/// Copy of the original ramp kept on disk while a profile is applied: if the app dies without
/// restoring it, the next start finds the file and puts the original back.
fn backup_path() -> PathBuf {
    crate::settings::data_dir().join("gamma-original.bin")
}

fn get_ramp() -> Option<Ramp> {
    let mut ramp: Ramp = [0; 768];
    unsafe {
        let dc = GetDC(HWND::default());
        let ok = GetDeviceGammaRamp(dc, ramp.as_mut_ptr().cast()).as_bool();
        ReleaseDC(HWND::default(), dc);
        ok.then_some(ramp)
    }
}

fn set_ramp(ramp: &Ramp) -> bool {
    unsafe {
        let dc = GetDC(HWND::default());
        let ok = SetDeviceGammaRamp(dc, ramp.as_ptr().cast()).as_bool();
        ReleaseDC(HWND::default(), dc);
        ok
    }
}

/// Brightness as a gamma curve (above 1 lifts shadows and midtones), then contrast around mid-grey.
fn curve(gamma: f64, contrast: f64) -> Ramp {
    let mut ramp: Ramp = [0; 768];
    for i in 0..256 {
        let v = (i as f64 / 255.0).powf(1.0 / gamma);
        let v = ((v - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
        let v = (v * 65535.0).round() as u16;
        ramp[i] = v;
        ramp[256 + i] = v;
        ramp[512 + i] = v;
    }
    ramp
}

/// Puts a curve on the display, or the original ramp back for `None` (and for a neutral curve).
fn set_curve(target: Option<(f64, f64)>) -> Result<(), String> {
    let target = target.filter(|&(g, c)| (g - 1.0).abs() > 0.001 || (c - 1.0).abs() > 0.001);
    let mut applied = APPLIED.lock().unwrap();
    if *applied == target {
        return Ok(());
    }
    let mut original = ORIGINAL.lock().unwrap();
    match target {
        Some((gamma, contrast)) => {
            if applied.is_none() {
                let ramp = get_ramp().ok_or("não foi possível ler a curva de cor do monitor")?;
                let bytes: Vec<u8> = ramp.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = std::fs::create_dir_all(crate::settings::data_dir());
                let _ = std::fs::write(backup_path(), bytes);
                *original = Some(ramp);
            }
            if !set_ramp(&curve(gamma, contrast)) {
                return Err("o Windows recusou esse ajuste (curva fora do limite permitido)".into());
            }
        }
        None => {
            if let Some(ramp) = original.as_ref() {
                if !set_ramp(ramp) {
                    return Err("não foi possível restaurar a curva de cor original".into());
                }
            }
            let _ = std::fs::remove_file(backup_path());
        }
    }
    *applied = target;
    Ok(())
}

/// Back to the original picture; called when the app quits.
pub fn restore() {
    let _ = set_curve(None);
}

/// A backup left on disk means the last run ended with a profile applied: undo it.
fn recover() {
    let Ok(bytes) = std::fs::read(backup_path()) else { return };
    if bytes.len() == 768 * 2 {
        let mut ramp: Ramp = [0; 768];
        for (v, b) in ramp.iter_mut().zip(bytes.chunks_exact(2)) {
            *v = u16::from_le_bytes([b[0], b[1]]);
        }
        set_ramp(&ramp);
    }
    let _ = std::fs::remove_file(backup_path());
}

/// Mirrors the display settings: `displayProfiles`, `displayProfile` and `displayByApp`.
pub fn apply(settings: &serde_json::Value) {
    let profiles = settings["displayProfiles"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|p| {
                    Some(Profile {
                        id: p["id"].as_str()?.to_owned(),
                        gamma: p["gamma"].as_f64()?.clamp(0.4, 2.5),
                        contrast: p["contrast"].as_f64()?.clamp(0.4, 1.6),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let by_app = settings["displayByApp"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(app, id)| Some((app.to_lowercase().trim_end_matches(".exe").to_owned(), id.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    let config = Config { profiles, manual: settings["displayProfile"].as_str().unwrap_or_default().to_owned(), by_app };
    let mut current = CONFIG.lock().unwrap();
    if current.as_ref() != Some(&config) {
        *current = Some(config);
        VERSION.fetch_add(1, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn display_active() -> Active {
    ACTIVE.lock().unwrap().clone().unwrap_or_default()
}

/// Shows a curve right away while a slider is dragged; the saved settings follow shortly after.
#[tauri::command]
pub fn display_preview(gamma: f64, contrast: f64) -> Result<(), String> {
    set_curve(Some((gamma.clamp(0.4, 2.5), contrast.clamp(0.4, 1.6))))
}

/// A profile by name for the AI: exact (ignoring case) first, then by part of the name.
fn find_profile<'a>(profiles: &'a [Value], name: &str) -> Result<&'a Value, String> {
    let wanted = name.trim().to_lowercase();
    let name_of = |p: &Value| p["name"].as_str().unwrap_or_default().to_lowercase();
    if let Some(p) = profiles.iter().find(|p| name_of(p) == wanted) {
        return Ok(p);
    }
    let partial: Vec<&Value> = profiles.iter().filter(|p| name_of(p).contains(&wanted)).collect();
    match partial.as_slice() {
        [p] => Ok(p),
        [] => Err(format!("Não existe perfil \"{name}\". Perfis: {}.", names(profiles))),
        _ => Err(format!("\"{name}\" combina com mais de um perfil: {}.", partial.iter().map(|p| p["name"].as_str().unwrap_or_default()).collect::<Vec<_>>().join(", "))),
    }
}

fn names(profiles: &[Value]) -> String {
    if profiles.is_empty() {
        return "nenhum criado".into();
    }
    profiles.iter().map(|p| p["name"].as_str().unwrap_or_default()).collect::<Vec<_>>().join(", ")
}

fn percent(v: &Value) -> i64 {
    (v.as_f64().unwrap_or(1.0) * 100.0).round() as i64
}

fn status() -> Result<String, String> {
    let settings = crate::settings::read();
    let profiles = settings["displayProfiles"].as_array().cloned().unwrap_or_default();
    let manual = settings["displayProfile"].as_str().unwrap_or_default();
    let name_of = |id: &str| profiles.iter().find(|p| p["id"] == id).and_then(|p| p["name"].as_str()).unwrap_or("Original").to_owned();
    let mut lines = vec![format!("Escolhido na aba Tela: {}", if manual.is_empty() { "Original".into() } else { name_of(manual) })];
    let active = display_active();
    if let Some(app) = &active.app {
        lines.push(format!("Na tela agora: {} (regra automática enquanto {app} está em foco)", name_of(&active.profile)));
    }
    lines.push("Perfis:".into());
    for p in &profiles {
        lines.push(format!("- {}: brilho {}%, contraste {}%", p["name"].as_str().unwrap_or_default(), percent(&p["gamma"]), percent(&p["contrast"])));
    }
    if profiles.is_empty() {
        lines.push("(nenhum)".into());
    }
    Ok(lines.join("\n"))
}

/// Picks a profile (or the original picture) and/or changes brightness and contrast of one.
fn set(input: &Value) -> Result<String, String> {
    let settings = crate::settings::read();
    let mut profiles = settings["displayProfiles"].as_array().cloned().unwrap_or_default();
    let mut chosen = settings["displayProfile"].as_str().unwrap_or_default().to_owned();
    if let Some(name) = crate::ai::tools::opt(input, "profile") {
        chosen = match name.trim().to_lowercase().as_str() {
            "original" | "padrão" | "normal" | "nenhum" => String::new(),
            _ => find_profile(&profiles, name)?["id"].as_str().unwrap_or_default().to_owned(),
        };
    }
    let gamma = input["brightness"].as_f64().map(|v| ((v / 100.0).clamp(0.5, 2.0) * 20.0).round() / 20.0);
    let contrast = input["contrast"].as_f64().map(|v| ((v / 100.0).clamp(0.5, 1.5) * 20.0).round() / 20.0);
    if gamma.is_some() || contrast.is_some() {
        if chosen.is_empty() {
            return Err(format!("A imagem original não tem ajuste. Escolha um perfil para ajustar: {}.", names(&profiles)));
        }
        let profile = profiles.iter_mut().find(|p| p["id"] == chosen.as_str()).ok_or("Perfil não encontrado")?;
        if let Some(g) = gamma {
            profile["gamma"] = g.into();
        }
        if let Some(c) = contrast {
            profile["contrast"] = c.into();
        }
    }
    crate::settings::patch(serde_json::json!({ "displayProfile": chosen, "displayProfiles": profiles }))?;

    let mut reply = match profiles.iter().find(|p| p["id"] == chosen.as_str()) {
        Some(p) => format!("Perfil {}: brilho {}%, contraste {}%.", p["name"].as_str().unwrap_or_default(), percent(&p["gamma"]), percent(&p["contrast"])),
        None => "Tela de volta à imagem original.".into(),
    };
    if let Some(app) = display_active().app {
        reply += &format!(" Enquanto {app} estiver em foco, a regra automática dele continua valendo.");
    }
    Ok(reply)
}

pub const TOOLS: &[crate::ai::tools::Tool] = &[
    crate::ai::tools::Tool {
        name: "display_status",
        description: "Mostra os perfis de tela da Navi (aba Tela: brilho e contraste do monitor), qual está escolhido e se uma regra automática por app está valendo agora.",
        schema: || serde_json::json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |_| "Vendo os perfis de tela".into(),
        run: |_| status(),
    },
    crate::ai::tools::Tool {
        name: "display_set",
        description: "Troca o perfil de tela da Navi (brilho e contraste do monitor) e/ou ajusta o brilho e o contraste de um perfil. profile é o nome de um perfil existente (ex.: Jogo, Noite) ou \"original\" para a imagem sem ajuste. brightness e contrast são porcentagens (100 = sem mudança; brilho de 50 a 200, contraste de 50 a 150) e mudam o perfil indicado em profile ou, sem ele, o perfil já escolhido; a imagem original não aceita ajuste. Para \"mais claro\" ou \"mais escuro\", veja os valores atuais em display_status e mude uns 10 a 20 pontos.",
        schema: || serde_json::json!({
            "type": "object",
            "properties": {
                "profile": { "type": "string", "description": "Nome do perfil, ou original" },
                "brightness": { "type": "number", "minimum": 50, "maximum": 200, "description": "Brilho em %" },
                "contrast": { "type": "number", "minimum": 50, "maximum": 150, "description": "Contraste em %" },
            },
            "additionalProperties": false,
        }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |i| match (crate::ai::tools::opt(i, "profile"), i["brightness"].is_number() || i["contrast"].is_number()) {
            (Some(p), false) => format!("Tela: perfil {p}"),
            (Some(p), true) => format!("Tela: ajustando {p}"),
            (None, _) => "Tela: ajustando o perfil".into(),
        },
        run: set,
    },
];

pub fn start(app: &AppHandle) {
    recover();
    let app = app.clone();
    std::thread::spawn(move || {
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let mut sys = sysinfo::System::new();
        let mut foreground = String::new();
        let mut seen = (u64::MAX, String::new());
        loop {
            let Some(config) = CONFIG.lock().unwrap().clone() else {
                std::thread::sleep(POLL);
                continue;
            };
            // The foreground app only matters while some rule depends on it. Clicking the island
            // or its settings focuses this process: that must not undo the app's profile.
            if config.by_app.is_empty() {
                foreground.clear();
            } else if let Some(current) = crate::spotify::foreground_app(&mut sys).filter(|a| *a != own) {
                foreground = current;
            }
            let key = (VERSION.load(Ordering::Relaxed), foreground.clone());
            if key != seen {
                seen = key;
                let rule = config.by_app.iter().find(|(a, _)| *a == foreground);
                let id = rule.map_or(&config.manual, |(_, id)| id);
                let profile = config.profiles.iter().find(|p| p.id == *id);
                if let Err(e) = set_curve(profile.map(|p| (p.gamma, p.contrast))) {
                    eprintln!("[ilha] display: {e}");
                }
                let active = Active {
                    profile: profile.map(|p| p.id.clone()).unwrap_or_default(),
                    app: rule.filter(|_| profile.is_some()).map(|(a, _)| a.clone()),
                };
                let mut current = ACTIVE.lock().unwrap();
                if current.as_ref() != Some(&active) {
                    *current = Some(active.clone());
                    drop(current);
                    let _ = app.emit("display://active", active);
                }
            }
            std::thread::sleep(POLL);
        }
    });
}
