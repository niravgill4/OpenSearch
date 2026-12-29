//! Commands said aloud. The browser listens only after it is asked to, for one command, with a
//! recogniser on this computer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use opensearch_assist::agent::Direction;
use opensearch_assist::voice::{parse, Command};

use crate::app::OpenSearchApp;
use crate::pages::voice;
use crate::webviews::Pane;

/// How long to wait for something to be said.
#[cfg(windows)]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

impl OpenSearchApp {
    pub(super) fn voice_command(&mut self, name: &str, _value: &str) -> bool {
        match name {
            "voice" => match self.listening.take() {
                Some(stop) => {
                    stop.store(true, Ordering::Relaxed);
                    self.status = "Stopped listening.".to_string();
                }
                None => self.listen(),
            },
            #[cfg(windows)]
            "voice_setup" => crate::windows_speech::open_speech_settings(),
            _ => return false,
        }
        true
    }

    pub(super) fn voice_page(&self, name: &str) -> Option<String> {
        (name == "voice").then(|| voice::voice(self.tab().notice.as_deref()))
    }

    #[cfg(windows)]
    fn listen(&mut self) {
        use crate::windows_speech::{listen, From, Heard};
        let stop = Arc::new(AtomicBool::new(false));
        self.listening = Some(Arc::clone(&stop));
        self.status = "Listening… Say a command, such as “search for tide tables”.".to_string();
        self.spawn_blocking(move || {
            let heard = listen(From::Microphone, PATIENCE, &stop);
            Box::new(move |app| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                app.listening = None;
                match heard {
                    Heard::Words(words) => app.heard(&words),
                    Heard::Nothing => app.status = "Nothing was understood. Try again, a little closer to the microphone.".to_string(),
                    Heard::NoRecogniser => app.no_voice("Windows has no English speech recognition yet. Add it below."),
                    Heard::NoMicrophone => app.no_voice("No microphone could be used. Connect one, or allow desktop apps to use it in Windows’ privacy settings."),
                    Heard::Failed(reason) => app.no_voice(&format!("Windows’ speech recognition did not start: {reason}")),
                }
            })
        });
    }

    #[cfg(not(windows))]
    fn listen(&mut self) {
        let _ = Arc::new(AtomicBool::new(false));
        self.no_voice("Spoken commands need the speech recognition that is part of Windows, so they work only there.");
    }

    fn no_voice(&mut self, reason: &str) {
        self.open("opensearch://voice");
        let id = self.tab().id;
        self.tell(id, reason);
    }

    /// Does what was said, if it is a command.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn heard(&mut self, words: &str) {
        let Some(command) = parse(words) else {
            self.status = format!("Heard “{words}”, which is not a command.");
            return;
        };
        self.status = format!("Heard “{words}”.");
        match command {
            Command::Search(query) => self.command(&format!("search:{query}")),
            Command::Open(target) => self.go(&target),
            Command::Back => self.command("back"),
            Command::Forward => self.command("forward"),
            Command::NewTab => self.command("new_tab"),
            Command::CloseTab => {
                let id = self.tab().id;
                self.command(&format!("close_tab:{id}"));
            }
            Command::Scroll(direction) => {
                let step = match direction {
                    Direction::Up => "scrollBy(0, -innerHeight * 0.85)",
                    Direction::Down => "scrollBy(0, innerHeight * 0.85)",
                    Direction::Top => "scrollTo(0, 0)",
                    Direction::Bottom => "scrollTo(0, document.documentElement.scrollHeight)",
                };
                self.run_in_shown_page(step);
            }
            Command::ReadPage => self.command("read_aloud"),
            Command::Stop => {
                self.run_in_shown_page("window.speechSynthesis && speechSynthesis.cancel()");
                self.command("stop");
            }
            Command::SavePage => self.command("save_page"),
            Command::Bookmark => self.command("bookmark"),
        }
    }

    fn run_in_shown_page(&self, script: &str) {
        let tab = self.tab();
        let pane = if tab.is_website() && tab.html.is_none() { Pane::Web } else { Pane::Own };
        if let Some(webview) = self.webviews.get(tab.id, pane) {
            let _ = webview.evaluate_script(script);
        }
    }
}
