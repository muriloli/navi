//! Modo Jogo: while on, everything that is not the game takes the back seat, and turning it off
//! undoes it all. The game is the last app seen fullscreen in the foreground (until one shows up,
//! whatever app is in front). It gets High priority and is exempt from power throttling. The
//! user's other processes get Below Normal priority and EcoQoS, which on hybrid CPUs also keeps
//! them on the efficiency cores, and their working sets are trimmed once. The power plan goes to
//! High performance, or to the "Best performance" power mode where that plan is hidden. Apps in
//! the `gameModeClose` setting are asked to close.
//!
//! The rest needs administrator rights: purging the standby list and pausing Windows Update,
//! Delivery Optimization, BITS and search indexing. The installer, which already runs elevated
//! and where the user accepts the terms, registers two scheduled tasks with highest privileges
//! that run `ilha.exe --game-mode-admin on|off`; starting a task needs no UAC prompt. The exe sits
//! in Program Files, so a non-admin process cannot swap what the tasks run.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows::core::{w, GUID};
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, OpenProcess, OpenProcessToken, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
    BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SET_QUOTA,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const POLL: Duration = Duration::from_secs(3);
const SERVICES: [&str; 5] = ["wuauserv", "UsoSvc", "DoSvc", "BITS", "WSearch"];
const TASK_ON: &str = "Navi\\ModoJogoOn";
const TASK_OFF: &str = "Navi\\ModoJogoOff";
/// Windows 11 power mode shown as "Melhor desempenho" in Settings.
const BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

/// Left alone: the shell, audio, input, overlays, voice chat, capture and anti-cheats.
const PROTECTED: &[&str] = &[
    "explorer", "dwm", "csrss", "winlogon", "fontdrvhost", "sihost", "ctfmon", "textinputhost", "audiodg", "shellexperiencehost",
    "startmenuexperiencehost", "searchhost", "msedgewebview2", "discord", "discordptb", "discordcanary", "teamspeak", "ts3client_win64",
    "obs64", "obs32", "streamlabs obs", "steam", "steamwebhelper", "gameoverlayui", "gameoverlayui64", "nvcontainer", "nvidia overlay",
    "nvsphelper64", "radeonsoftware", "amdrsserv", "vgc", "vgtray", "easyanticheat", "easyanticheat_eos", "beservice", "faceit",
    "faceitclient", "ricochet", "eaanticheat.gameservice",
];

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn NtSetSystemInformation(class: i32, info: *const std::ffi::c_void, len: u32) -> i32;
}
// Undocumented, so missing from powrprof.lib: bound straight to the DLL.
#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetEffectiveOverlayScheme(scheme: *mut GUID) -> u32;
    fn PowerSetActiveOverlayScheme(scheme: GUID) -> u32;
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    active: bool,
    game: String,
    contained: usize,
    freed_mb: u64,
    closed: usize,
    /// The administrator part is available (installed tasks, or this process is elevated).
    elevated: bool,
}

/// What has to be put back even if the app dies mid-session; kept on disk until restored.
#[derive(Default, Serialize, Deserialize)]
struct Journal {
    plan: Option<String>,
    overlay: Option<u128>,
}

struct Session {
    journal: Journal,
    game: Option<(Pid, u64)>,
    /// The game came from a fullscreen window: alt-tabbing to another app does not replace it.
    locked: bool,
    /// Processes we changed, with their start time (pids get reused) and original priority class.
    touched: HashMap<Pid, (u64, u32)>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

fn journal_path() -> PathBuf {
    crate::settings::data_dir().join("gamemode.json")
}

/// Services the elevated helper stopped, so `off` starts exactly those again.
fn admin_journal_path() -> PathBuf {
    crate::settings::data_dir().join("gamemode-admin.json")
}

fn command(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

fn admin_available() -> bool {
    elevated() || command("schtasks", &["/Query", "/TN", TASK_ON]).is_some()
}

fn run_admin(on: bool) {
    if elevated() {
        admin(on);
    } else {
        let _ = command("schtasks", &["/Run", "/TN", if on { TASK_ON } else { TASK_OFF }]);
    }
}

/// The elevated half, run by the scheduled tasks (`ilha.exe --game-mode-admin on|off`).
pub fn admin(on: bool) {
    if on {
        let stopped: Vec<&str> = SERVICES
            .into_iter()
            .filter(|s| command("sc", &["query", s]).is_some_and(|out| out.contains("RUNNING")) && command("sc", &["stop", s]).is_some())
            .collect();
        let _ = std::fs::write(admin_journal_path(), serde_json::to_vec(&stopped).unwrap_or_default());
        purge_standby_list();
    } else if let Ok(bytes) = std::fs::read(admin_journal_path()) {
        // The journal lives in a folder the user can write: only ever start services from our own list.
        let stopped: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
        for service in SERVICES.into_iter().filter(|s| stopped.iter().any(|x| x == s)) {
            let _ = command("sc", &["start", service]);
        }
        let _ = std::fs::remove_file(admin_journal_path());
    }
}

fn active_plan() -> Option<String> {
    command("powercfg", &["/getactivescheme"])?
        .split_whitespace()
        .find(|t| t.len() == 36 && t.matches('-').count() == 4)
        .map(str::to_owned)
}

fn with_process(pid: Pid, f: impl FnOnce(HANDLE)) -> bool {
    let access = PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA;
    let Ok(handle) = (unsafe { OpenProcess(access, false, pid.as_u32()) }) else { return false };
    f(handle);
    let _ = unsafe { CloseHandle(handle) };
    true
}

/// `Some(true)`: EcoQoS. `Some(false)`: never throttled. `None`: back to Windows' own judgement.
fn set_throttling(handle: HANDLE, eco: Option<bool>) {
    let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if eco.is_some() { speed } else { 0 },
        StateMask: if eco == Some(true) { speed } else { 0 },
    };
    let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let _ = unsafe { SetProcessInformation(handle, ProcessPowerThrottling, &state as *const _ as _, size) };
}

fn purge_standby_list() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, w!("SeProfileSingleProcessPrivilege"), &mut luid).is_ok() {
            let privileges = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            if AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None).is_ok() {
                // SystemMemoryListInformation / MemoryPurgeStandbyList
                let purge = 4i32;
                NtSetSystemInformation(80, &purge as *const _ as _, 4);
            }
        }
        let _ = CloseHandle(token);
    }
}

fn foreground_pid() -> Pid {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    Pid::from_u32(pid)
}

fn name(sys: &System, pid: Pid) -> String {
    sys.process(pid).map_or(String::new(), |p| p.name().to_string_lossy().to_lowercase().trim_end_matches(".exe").to_owned())
}

fn in_tree(sys: &System, mut pid: Pid, root: Pid) -> bool {
    for _ in 0..8 {
        if pid == root {
            return true;
        }
        match sys.process(pid).and_then(|p| p.parent()) {
            Some(parent) => pid = parent,
            None => return false,
        }
    }
    false
}

fn restore_process(sys: &System, pid: Pid, (start, priority): (u64, u32)) {
    if sys.process(pid).is_some_and(|p| p.start_time() == start) {
        with_process(pid, |h| {
            let _ = unsafe { SetPriorityClass(h, PROCESS_CREATION_FLAGS(priority)) };
            set_throttling(h, None);
        });
    }
}

fn refresh(sys: &mut System) {
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_user(UpdateKind::OnlyIfNotSet));
}

/// One pass: follows the game and contains whatever started since the last pass.
fn tick(sys: &mut System, session: &mut Session, first: bool) {
    refresh(sys);
    let own = Pid::from_u32(std::process::id());
    let user = sys.process(own).and_then(|p| p.user_id()).cloned();

    if session.game.is_some_and(|(pid, start)| sys.process(pid).is_none_or(|p| p.start_time() != start)) {
        session.game = None;
        session.locked = false;
    }
    let front = foreground_pid();
    let fullscreen = crate::island::is_foreground_fullscreen();
    let candidate = front != own && !PROTECTED.contains(&name(sys, front).as_str()) && sys.process(front).is_some();
    if candidate && session.game.is_none_or(|(pid, _)| pid != front) && (fullscreen || !session.locked) {
        if let Some((old, _)) = session.game {
            if let Some(original) = session.touched.remove(&old) {
                restore_process(sys, old, original);
            }
        }
        session.game = Some((front, sys.process(front).map_or(0, |p| p.start_time())));
        session.locked = fullscreen;
        with_process(front, |h| {
            let priority = unsafe { GetPriorityClass(h) };
            session.touched.insert(front, (sys.process(front).map_or(0, |p| p.start_time()), priority));
            let _ = unsafe { SetPriorityClass(h, HIGH_PRIORITY_CLASS) };
            set_throttling(h, Some(false));
        });
    }
    let game = session.game.map(|(pid, _)| pid);

    for (&pid, process) in sys.processes() {
        if pid == own
            || session.touched.contains_key(&pid)
            || process.user_id() != user.as_ref()
            || game.is_some_and(|g| in_tree(sys, pid, g))
            || PROTECTED.contains(&name(sys, pid).as_str())
        {
            continue;
        }
        with_process(pid, |h| {
            let priority = unsafe { GetPriorityClass(h) };
            // An app the user raised (OBS, a render) keeps its place.
            if priority != NORMAL_PRIORITY_CLASS.0 && priority != BELOW_NORMAL_PRIORITY_CLASS.0 {
                return;
            }
            session.touched.insert(pid, (process.start_time(), priority));
            let _ = unsafe { SetPriorityClass(h, BELOW_NORMAL_PRIORITY_CLASS) };
            set_throttling(h, Some(true));
            if first {
                let _ = unsafe { K32EmptyWorkingSet(h) };
            }
        });
    }

    let mut state = STATE.lock().unwrap();
    state.game = game.map(|g| name(sys, g)).unwrap_or_default();
    state.contained = session.touched.len() - usize::from(game.is_some_and(|g| session.touched.contains_key(&g)));
}

fn begin() -> State {
    let mut sys = System::new();
    sys.refresh_memory();
    let used_before = sys.used_memory();

    let closed = crate::settings::read()["gameModeClose"]
        .as_array()
        .map(|apps| {
            apps.iter()
                .filter_map(|a| a.as_str())
                .filter(|a| command("taskkill", &["/IM", &format!("{}.exe", a.trim_end_matches(".exe"))]).is_some())
                .count()
        })
        .unwrap_or(0);

    let mut journal = Journal { plan: active_plan(), ..Default::default() };
    if command("powercfg", &["/setactive", "SCHEME_MIN"]).is_none() {
        let mut overlay = GUID::zeroed();
        if unsafe { PowerGetEffectiveOverlayScheme(&mut overlay) } == 0 && unsafe { PowerSetActiveOverlayScheme(BEST_PERFORMANCE) } == 0 {
            journal.overlay = Some(overlay.to_u128());
        }
    }
    let elevated = admin_available();
    if elevated {
        run_admin(true);
    }
    let _ = std::fs::write(journal_path(), serde_json::to_vec(&journal).unwrap_or_default());

    let mut session = Session { journal, game: None, locked: false, touched: HashMap::new() };
    *STATE.lock().unwrap() = State { active: true, closed, elevated, ..Default::default() };
    tick(&mut sys, &mut session, true);
    std::thread::sleep(Duration::from_millis(300));
    sys.refresh_memory();
    STATE.lock().unwrap().freed_mb = used_before.saturating_sub(sys.used_memory()) / 1024 / 1024;
    *SESSION.lock().unwrap() = Some(session);

    std::thread::spawn(|| {
        let mut sys = System::new();
        loop {
            std::thread::sleep(POLL);
            let mut guard = SESSION.lock().unwrap();
            let Some(session) = guard.as_mut() else { return };
            tick(&mut sys, session, false);
        }
    });
    STATE.lock().unwrap().clone()
}

fn undo_journal(journal: &Journal) {
    if let Some(plan) = &journal.plan {
        let _ = command("powercfg", &["/setactive", plan]);
    }
    if let Some(overlay) = journal.overlay {
        unsafe { PowerSetActiveOverlayScheme(GUID::from_u128(overlay)) };
    }
    let _ = std::fs::remove_file(journal_path());
}

/// Turns the mode off, putting back every process, the power plan and the services.
pub fn restore() {
    let Some(session) = SESSION.lock().unwrap().take() else { return };
    let mut sys = System::new();
    refresh(&mut sys);
    for (pid, original) in session.touched {
        restore_process(&sys, pid, original);
    }
    undo_journal(&session.journal);
    if admin_journal_path().exists() {
        run_admin(false);
    }
    *STATE.lock().unwrap() = State::default();
}

/// A journal left on disk means the last run ended with the mode on: undo what it recorded.
pub fn recover() {
    if let Some(journal) = std::fs::read(journal_path()).ok().and_then(|b| serde_json::from_slice::<Journal>(&b).ok()) {
        undo_journal(&journal);
    }
    if admin_journal_path().exists() {
        run_admin(false);
    }
}

#[tauri::command(async)]
pub fn game_mode(on: bool) -> State {
    if on && SESSION.lock().unwrap().is_none() {
        return begin();
    }
    if !on {
        restore();
    }
    game_mode_state()
}

#[tauri::command]
pub fn game_mode_state() -> State {
    let mut state = STATE.lock().unwrap().clone();
    state.elevated = admin_available();
    state
}
