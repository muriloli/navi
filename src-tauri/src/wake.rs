//! "Hey Navi" wake phrase. Windows' own speech engine (en-US, ships with Windows) listens for a
//! small grammar in a hidden PowerShell; it is local, free and nearly idle between phrases.
//! Look-alike phrases are in the grammar as decoys so they win instead of the wake phrase.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEFAULT_THRESHOLD: f64 = 0.75;

static CHILD: Mutex<Option<Child>> = Mutex::new(None);

const SCRIPT: &str = r#"
Add-Type -AssemblyName System.Speech
$r = New-Object System.Speech.Recognition.SpeechRecognitionEngine([Globalization.CultureInfo]'en-US')
$r.SetInputToDefaultAudioDevice()
$c = New-Object System.Speech.Recognition.Choices
$c.Add([string[]]@('hey navi','ok navi','hey mary','hey baby','hey nancy','hey now','hey daddy','hey buddy','navy','hey you','hey there','okay','hey man'))
$r.LoadGrammar((New-Object System.Speech.Recognition.Grammar((New-Object System.Speech.Recognition.GrammarBuilder($c)))))
while (Get-Process -Id $env:NAVI_PARENT -ErrorAction SilentlyContinue) {
  $res = $r.Recognize([TimeSpan]::FromSeconds(5))
  if ($res -and $res.Text -like '*navi' -and $res.Confidence -ge [double]$env:NAVI_THRESHOLD) {
    [Console]::Out.WriteLine('WAKE')
    [Console]::Out.Flush()
  }
}
"#;

fn spawn(app: &AppHandle, threshold: f64) -> Option<Child> {
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("NAVI_PARENT", std::process::id().to_string())
        .env("NAVI_THRESHOLD", threshold.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| eprintln!("[ilha] wake: {e}"))
        .ok()?;
    let stdout = child.stdout.take()?;
    let app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.trim() == "WAKE" {
                let _ = app.emit("voice://wake", ());
            }
        }
    });
    Some(child)
}

/// Starts or stops the listener to match the `wakeWord` setting.
/// `wakeThreshold` (0–1, no UI) tunes how sure the engine must be; lower catches more and errs more.
pub fn apply(app: &AppHandle, settings: &Value) {
    let enabled = settings["wakeWord"].as_bool() == Some(true);
    let mut child = CHILD.lock().unwrap();
    match (enabled, child.as_mut()) {
        (true, None) => *child = spawn(app, settings["wakeThreshold"].as_f64().unwrap_or(DEFAULT_THRESHOLD)),
        (false, Some(running)) => {
            let _ = running.kill();
            *child = None;
        }
        _ => {}
    }
}
