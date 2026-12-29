//! Turns one spoken command into text with the speech recogniser that is part of Windows (SAPI).
//! It works on this computer alone: nothing said is sent anywhere or kept.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    Words(String),
    /// Nothing was said in time, or it could not be made out.
    Nothing,
    NoRecogniser,
    NoMicrophone,
    Failed(String),
}

/// What to listen to.
pub enum From<'a> {
    Microphone,
    /// A sound file.
    #[allow(dead_code)]
    File(&'a std::path::Path),
}

struct Com;

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Listens for one command, for at most `limit` or until `stop` is set. It blocks.
pub fn listen(from: From, limit: Duration, stop: &AtomicBool) -> Heard {
    // Everything made here is dropped before COM is closed.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok().then_some(Com);
    let heard = unsafe { hear(from, limit, stop) }.unwrap_or_else(|e| match e {
        Problem::Heard(heard) => heard,
        Problem::Windows(e) => Heard::Failed(e.message()),
    });
    drop(com);
    heard
}

enum Problem {
    Heard(Heard),
    Windows(windows::core::Error),
}

impl std::convert::From<windows::core::Error> for Problem {
    fn from(e: windows::core::Error) -> Self {
        Self::Windows(e)
    }
}

unsafe fn hear(from: From, limit: Duration, stop: &AtomicBool) -> Result<Heard, Problem> {
    let (token, language) = english_recogniser().ok_or(Problem::Heard(Heard::NoRecogniser))?;
    let recogniser: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
    recogniser.SetRecognizer(&token)?;
    match from {
        From::Microphone => {
            let input = default_microphone().ok_or(Problem::Heard(Heard::NoMicrophone))?;
            recogniser.SetInput(&input, true).map_err(|_| Problem::Heard(Heard::NoMicrophone))?;
        }
        From::File(path) => {
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            stream.BindToFile(&HSTRING::from(path), SPFM_OPEN_READONLY, None, None, 0)?;
            recogniser.SetInput(&stream, true)?;
        }
    }
    let context = recogniser.CreateRecoContext()?;
    context.SetNotifyWin32Event()?;
    let interest = interest(&[SPEI_RECOGNITION, SPEI_FALSE_RECOGNITION, SPEI_END_SR_STREAM]);
    context.SetInterest(interest, interest)?;
    let grammar = context.CreateGrammar(1)?;
    // Windows reads a grammar only from a file. It holds the phrases below and nothing private.
    let file = std::env::temp_dir().join(format!("opensearch-phrases-{:016x}.xml", rand::random::<u64>()));
    std::fs::write(&file, phrases(language)).map_err(|e| Problem::Heard(Heard::Failed(e.to_string())))?;
    let loaded = grammar.LoadCmdFromFile(&HSTRING::from(file.as_path()), SPLO_STATIC);
    let _ = std::fs::remove_file(&file);
    loaded?;
    grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE)?;

    let start = Instant::now();
    while start.elapsed() < limit && !stop.load(Ordering::Relaxed) {
        let _ = context.WaitForNotifyEvent(100);
        loop {
            let (mut event, mut count) = (SPEVENT::default(), 0);
            if context.GetEvents(1, &mut event, &mut count).is_err() || count == 0 {
                break;
            }
            // The low half is the event, the high half what `lParam` holds.
            let (kind, holds) = (event._bitfield & 0xffff, event._bitfield >> 16);
            let result = (holds == SPET_LPARAM_IS_OBJECT.0 && event.lParam.0 != 0)
                .then(|| windows::core::IUnknown::from_raw(event.lParam.0 as *mut _));
            if kind == SPEI_RECOGNITION.0 {
                let words = result.and_then(|r| r.cast::<ISpRecoResult>().ok()).and_then(|r| words_of(&r));
                return Ok(words.map_or(Heard::Nothing, Heard::Words));
            }
            if kind == SPEI_FALSE_RECOGNITION.0 || kind == SPEI_END_SR_STREAM.0 {
                return Ok(Heard::Nothing);
            }
        }
    }
    Ok(Heard::Nothing)
}

/// What was said, unless the recogniser itself thinks that it is probably wrong.
unsafe fn words_of(result: &ISpRecoResult) -> Option<String> {
    let phrase = result.GetPhrase().ok()?;
    let sure = (*phrase).Base.Rule.Confidence >= 0;
    CoTaskMemFree(Some(phrase as *const _));
    let mut text = windows::core::PWSTR::null();
    // The whole phrase, as people write it.
    result.GetText(u32::MAX, u32::MAX, true, &mut text, None).ok()?;
    let words = text.to_string().ok();
    CoTaskMemFree(Some(text.0 as *const _));
    words.filter(|w| sure && !w.trim().is_empty())
}

fn interest(events: &[SPEVENTENUM]) -> u64 {
    // SAPI wants the two reserved flags set as well (SPFEI_FLAGCHECK).
    events.iter().fold(1 << 30 | 1 << 33, |all, e| all | 1 << e.0)
}

/// A recogniser of English, which the commands are in, and its language number.
unsafe fn english_recogniser() -> Option<(ISpObjectToken, u16)> {
    let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
    category.SetId(SPCAT_RECOGNIZERS, false).ok()?;
    // American, British, Australian, Canadian, New Zealand, Irish, South African, Indian.
    [0x409u16, 0x809, 0xc09, 0x1009, 0x1409, 0x1809, 0x1c09, 0x4009].into_iter().find_map(|language| {
        let found = category.EnumTokens(&HSTRING::from(format!("Language={language:x}")), PCWSTR::null()).ok()?;
        let mut token = None;
        found.Next(1, &mut token, None).ok()?;
        Some((token?, language))
    })
}

unsafe fn default_microphone() -> Option<ISpObjectToken> {
    let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
    category.SetId(SPCAT_AUDIOIN, false).ok()?;
    let id = category.GetDefaultTokenId().ok()?;
    let token: Option<ISpObjectToken> = CoCreateInstance(&SpObjectToken, None, CLSCTX_ALL).ok();
    let ready = token.filter(|t| t.SetId(PCWSTR::null(), PCWSTR(id.0), false).is_ok());
    CoTaskMemFree(Some(id.0 as *const _));
    ready
}

/// The grammar: the phrases of `opensearch_assist::voice`, and free words after some of them.
fn phrases(language: u16) -> String {
    use opensearch_assist::voice::{FIXED, OPEN, SEARCH};
    let fixed = FIXED.iter().map(|p| format!("<P>{p}</P>"));
    let open_ended = SEARCH.iter().chain(OPEN).map(|p| format!("<P>{p} <DICTATION MIN=\"1\" MAX=\"INF\"/></P>"));
    format!(
        r#"<GRAMMAR LANGID="{language:x}"><RULE NAME="command" TOPLEVEL="ACTIVE"><L>{}</L></RULE></GRAMMAR>"#,
        fixed.chain(open_ended).collect::<String>()
    )
}

/// Opens the part of Windows' settings where a speech language can be added.
pub fn open_speech_settings() {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe {
        ShellExecuteW(None, w!("open"), w!("ms-settings:speech"), None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Has Windows say `words` into a sound file.
    unsafe fn say(words: &str, file: &std::path::Path) -> windows::core::Result<()> {
        use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: 16_000,
            nAvgBytesPerSec: 32_000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SPDFID_WaveFormatEx
        let kind = windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
        stream.BindToFile(&HSTRING::from(file), SPFM_CREATE_ALWAYS, Some(&kind), Some(&format), 0)?;
        let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
        voice.SetOutput(&stream, false)?;
        voice.Speak(&HSTRING::from(words), 0, None)?;
        stream.Close()
    }

    #[test]
    fn a_spoken_command_is_understood() {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let file = std::env::temp_dir().join(format!("opensearch-said-{}.wav", std::process::id()));
        if let Err(e) = unsafe { say("open a new tab", &file) } {
            eprintln!("SKIPPED: this Windows has no voice to test with: {e}");
            return;
        }
        let heard = listen(From::File(&file), Duration::from_secs(20), &AtomicBool::new(false));
        let searched = unsafe { say("search for weather in london", &file) }
            .map(|()| listen(From::File(&file), Duration::from_secs(20), &AtomicBool::new(false)));
        let _ = std::fs::remove_file(&file);
        eprintln!("SPEECH heard {heard:?} and {searched:?}");
        if heard == Heard::NoRecogniser {
            eprintln!("SKIPPED: this Windows has no English speech recogniser");
            return;
        }
        assert!(matches!(&heard, Heard::Words(w) if opensearch_assist::voice::parse(w) == Some(opensearch_assist::voice::Command::NewTab)));
        assert!(matches!(&searched, Ok(Heard::Words(w)) if w.to_lowercase().starts_with("search for")));
        if com {
            unsafe { CoUninitialize() };
        }
    }
}
