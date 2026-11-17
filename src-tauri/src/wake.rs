//! "Hey Navi" wake phrase, heard by Windows' own speech recognizer (Windows.Media.SpeechRecognition),
//! offline, in Brazilian Portuguese: the engine that ships with a pt-BR Windows. The old desktop
//! engine (System.Speech) this used to rely on is no longer installed on recent Windows 11 builds.
//! A small SRGS grammar holds the wake phrases, some look-alikes as decoys and a garbage rule, so
//! ordinary speech matches those instead of the wake phrase.

use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::voice::RECORDING;
use tauri::{AppHandle, Emitter};
use windows::core::{Interface, HSTRING};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Globalization::Language;
use windows::Media::SpeechRecognition::{
    ISpeechRecognitionConstraint, SpeechContinuousRecognitionCompletedEventArgs, SpeechContinuousRecognitionResultGeneratedEventArgs,
    SpeechContinuousRecognitionSession, SpeechRecognitionConfidence, SpeechRecognitionGrammarFileConstraint, SpeechRecognitionResultStatus,
    SpeechRecognizer,
};
use windows::Storage::StorageFile;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const LANGUAGE: &str = "pt-BR";
/// After a failure (no microphone, recognizer missing), wait before trying again.
const RETRY: Duration = Duration::from_secs(10);

const GRAMMAR: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<grammar version="1.0" xml:lang="pt-BR" root="frase" xmlns="http://www.w3.org/2001/06/grammar">
  <rule id="frase" scope="public">
    <one-of>
      <item>ei navi</item>
      <item>hey navi</item>
      <item>oi navi</item>
      <item>ok navi</item>
      <item>ei návi</item>
      <item>oi návi</item>
      <item>hey návi</item>
      <item>ok návi</item>
      <item>ei você</item>
      <item>ei amigo</item>
      <item>oi gente</item>
      <item>ok</item>
      <item>vamos</item>
      <item><ruleref special="GARBAGE"/></item>
    </one-of>
  </rule>
</grammar>
"#;

/// Set to false to stop the running listener.
static RUNNING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// Starts or stops the listener to match the `wakeWord` setting.
/// `wakeThreshold` (0–1, no UI): below 0.5 low-confidence matches count too.
pub fn apply(app: &AppHandle, settings: &Value) {
    let enabled = settings["wakeWord"].as_bool() == Some(true);
    let lenient = settings["wakeThreshold"].as_f64().is_some_and(|t| t < 0.5);
    let mut running = RUNNING.lock().unwrap();
    match (enabled, running.as_ref()) {
        (true, None) => {
            let flag = Arc::new(AtomicBool::new(true));
            *running = Some(flag.clone());
            let app = app.clone();
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                while flag.load(Ordering::Relaxed) {
                    if let Err(e) = listen(&app, &flag, lenient) {
                        eprintln!("[ilha] wake: {e}");
                        std::thread::sleep(RETRY);
                    }
                }
            });
        }
        (false, Some(flag)) => {
            flag.store(false, Ordering::Relaxed);
            *running = None;
        }
        _ => {}
    }
}

/// One recognition session, until it ends by itself (it is then restarted) or the setting is turned off.
fn listen(app: &AppHandle, flag: &AtomicBool, lenient: bool) -> Result<(), String> {
    let path = crate::settings::data_dir().join("wake.grxml");
    let _ = std::fs::create_dir_all(crate::settings::data_dir());
    std::fs::write(&path, GRAMMAR).map_err(|e| e.to_string())?;

    let session = (|| -> windows::core::Result<(SpeechRecognizer, SpeechContinuousRecognitionSession, SpeechRecognitionResultStatus)> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
        let recognizer = SpeechRecognizer::Create(&Language::CreateLanguage(&HSTRING::from(LANGUAGE))?)?;
        let constraint = SpeechRecognitionGrammarFileConstraint::Create(&file)?;
        recognizer.Constraints()?.Append(&constraint.cast::<ISpeechRecognitionConstraint>()?)?;
        let status = recognizer.CompileConstraintsAsync()?.get()?.Status()?;
        let session = recognizer.ContinuousRecognitionSession()?;
        Ok((recognizer, session, status))
    })();
    let (_recognizer, session, status) = session.map_err(|e| format!("reconhecimento de fala em {LANGUAGE} indisponível: {e}"))?;
    if status != SpeechRecognitionResultStatus::Success {
        return Err(format!("gramática não compilou: {status:?}"));
    }

    let (done_tx, done_rx) = mpsc::channel::<Event>();
    let woke_tx = done_tx.clone();
    let run = (|| -> windows::core::Result<()> {
        // Without this the session ends after a few seconds of silence.
        session.SetAutoStopSilenceTimeout(TimeSpan { Duration: 24 * 3600 * 10_000_000 })?;
        session.ResultGenerated(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionResultGeneratedEventArgs>::new(
            move |_, args| {
                let Some(args) = args.as_ref() else { return Ok(()) };
                let result = args.Result()?;
                let text = result.Text()?.to_string().to_lowercase().replace('á', "a");
                let confidence = result.Confidence()?;
                let sure = confidence == SpeechRecognitionConfidence::High
                    || confidence == SpeechRecognitionConfidence::Medium
                    || (lenient && confidence == SpeechRecognitionConfidence::Low);
                if text.ends_with("navi") && sure {
                    let _ = woke_tx.send(Event::Woke);
                }
                Ok(())
            },
        ))?;
        session.Completed(&TypedEventHandler::<SpeechContinuousRecognitionSession, SpeechContinuousRecognitionCompletedEventArgs>::new(
            move |_, _| {
                let _ = done_tx.send(Event::Ended);
                Ok(())
            },
        ))?;
        session.StartAsync()?.get()
    })();
    run.map_err(|e| format!("não foi possível escutar o microfone: {e}"))?;

    loop {
        // Off, or the microphone is being recorded (the shortcut): sharing it with the recognizer
        // leaves the recording nearly silent, so step aside until it is done.
        if !flag.load(Ordering::Relaxed) || RECORDING.load(Ordering::Relaxed) {
            let _ = session.StopAsync().and_then(|a| a.get());
            wait_recording(Duration::ZERO);
            return Ok(());
        }
        match done_rx.recv_timeout(Duration::from_millis(300)) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(Event::Woke) => {
                let _ = session.StopAsync().and_then(|a| a.get());
                let _ = app.emit("voice://wake", ());
                // The island opens and starts recording a moment later.
                wait_recording(Duration::from_secs(5));
                return Ok(());
            }
            // The session ended by itself (device change, error): pause, then start a new one.
            _ => {
                std::thread::sleep(Duration::from_secs(1));
                return Ok(());
            }
        }
    }
}

enum Event {
    Woke,
    Ended,
}

/// Waits up to `start` for a recording to begin, then until it ends.
fn wait_recording(start: Duration) {
    let begun = Instant::now();
    while !RECORDING.load(Ordering::Relaxed) && begun.elapsed() < start {
        std::thread::sleep(Duration::from_millis(100));
    }
    while RECORDING.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}
