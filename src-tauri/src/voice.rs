//! Speech to text with the Windows recognizer (pt-BR dictation). Free and needs no API key;
//! accuracy depends on "Online speech recognition" being on in Windows privacy settings.

use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use windows::core::{Interface, HSTRING};
use windows::Foundation::{IAsyncOperation, TimeSpan, TypedEventHandler};
use windows::Globalization::Language;
use windows::Media::SpeechRecognition::{
    ISpeechRecognitionConstraint, SpeechRecognitionResult, SpeechRecognitionResultStatus, SpeechRecognitionScenario,
    SpeechRecognitionTopicConstraint, SpeechRecognizer, SpeechRecognitionHypothesisGeneratedEventArgs,
};

const LANGUAGE: &str = "pt-BR";
const INITIAL_SILENCE: TimeSpan = TimeSpan { Duration: 60_000_000 };
const END_SILENCE: TimeSpan = TimeSpan { Duration: 12_000_000 };
const PRIVACY_NOT_ACCEPTED: i32 = 0x8004_5509_u32 as i32;
const ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;

static CURRENT: Mutex<Option<IAsyncOperation<SpeechRecognitionResult>>> = Mutex::new(None);

fn explain(e: windows::core::Error) -> String {
    match e.code().0 {
        PRIVACY_NOT_ACCEPTED => "Ative o reconhecimento de fala online em Configurações do Windows → Privacidade e segurança → Fala.".into(),
        ACCESS_DENIED => "Sem acesso ao microfone. Libere em Configurações do Windows → Privacidade e segurança → Microfone (inclusive para apps da área de trabalho).".into(),
        _ => format!("Reconhecimento de fala falhou: {}", e.message()),
    }
}

fn recognizer(partial: Channel<String>, last: Arc<Mutex<String>>) -> windows::core::Result<SpeechRecognizer> {
    let recognizer = SpeechRecognizer::Create(&Language::CreateLanguage(&HSTRING::from(LANGUAGE))?)?;
    let dictation = SpeechRecognitionTopicConstraint::Create(SpeechRecognitionScenario::Dictation, &HSTRING::from("ditado"))?;
    recognizer.Constraints()?.Append(&dictation.cast::<ISpeechRecognitionConstraint>()?)?;
    let timeouts = recognizer.Timeouts()?;
    timeouts.SetInitialSilenceTimeout(INITIAL_SILENCE)?;
    timeouts.SetEndSilenceTimeout(END_SILENCE)?;
    recognizer.HypothesisGenerated(&TypedEventHandler::new(
        move |_, args: &Option<SpeechRecognitionHypothesisGeneratedEventArgs>| {
            if let Some(args) = args {
                let text = args.Hypothesis()?.Text()?.to_string();
                *last.lock().unwrap() = text.clone();
                let _ = partial.send(text);
            }
            Ok(())
        },
    ))?;
    Ok(recognizer)
}

/// Listens for one utterance (ends after a short silence) and returns the text.
/// `voice_stop` ends it early, keeping what was heard so far.
#[tauri::command(async)]
pub fn voice_listen(on_partial: Channel<String>) -> Result<String, String> {
    crate::com_init();
    let last = Arc::new(Mutex::new(String::new()));
    let recognizer = recognizer(on_partial, last.clone()).map_err(explain)?;
    let compiled = recognizer.CompileConstraintsAsync().and_then(|op| op.get()).map_err(explain)?;
    if compiled.Status().map_err(explain)? != SpeechRecognitionResultStatus::Success {
        return Err("O reconhecimento de fala em português não está disponível. Instale o pacote de fala pt-BR em Configurações do Windows → Hora e idioma → Fala.".into());
    }
    let operation = recognizer.RecognizeAsync().map_err(explain)?;
    *CURRENT.lock().unwrap() = Some(operation.clone());
    let result = operation.get();
    CURRENT.lock().unwrap().take();
    match result {
        Ok(result) => match result.Status().map_err(explain)? {
            SpeechRecognitionResultStatus::Success => Ok(result.Text().map_err(explain)?.to_string()),
            SpeechRecognitionResultStatus::TimeoutExceeded | SpeechRecognitionResultStatus::UserCanceled => {
                Ok(last.lock().unwrap().clone())
            }
            SpeechRecognitionResultStatus::MicrophoneUnavailable => Err("Nenhum microfone disponível.".into()),
            SpeechRecognitionResultStatus::NetworkFailure => Err("Sem conexão para o reconhecimento de fala online.".into()),
            status => Err(format!("Não entendi ({status:?}).")),
        },
        // Cancelled by voice_stop.
        Err(_) => Ok(last.lock().unwrap().clone()),
    }
}

#[tauri::command]
pub fn voice_stop() {
    if let Some(operation) = CURRENT.lock().unwrap().take() {
        let _ = operation.Cancel();
    }
}
