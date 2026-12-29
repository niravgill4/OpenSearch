//! Help with what is on the screen or in the library: answers, summaries, translations,
//! comparisons and reading aloud. Everything is done on this computer, by a local model if the
//! user has chosen one and by quoting the pages if not.

use std::sync::PoisonError;
use std::time::{Duration, Instant};

use opensearch_assist::model::{recommend, total_ram, Cancel, InstalledModel, OllamaClient, DEFAULT_URL};
use opensearch_assist::tasks::{
    check_answer, check_comparison, prompt, tidy_reply, without_model, CheckedAnswer, ComparisonTable, Offline,
    Quote, Source, Task, MAX_SOURCES,
};
use opensearch_assist::voice::speakable;
use opensearch_docs::compare::compare_pages;

use crate::app::{Job, OpenSearchApp};
use crate::pages::help;
use crate::webviews::Pane;

/// How often a growing answer is drawn again.
const REDRAW: Duration = Duration::from_millis(400);
/// How long the other tabs get to hand over their text.
const READING: Duration = Duration::from_millis(1500);
const COMPARE_PAGE: &str = "opensearch://compare";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Answer(String),
    Summarise,
    Explain,
    Translate(String),
    Compare,
}

pub(crate) enum Found {
    /// The user has yet to choose what to do.
    Nothing,
    Working(String),
    Failed(String),
    Answer(CheckedAnswer),
    Text(String),
    Points(Vec<String>),
    Quotes(Vec<Quote>),
    Table(ComparisonTable),
}

/// Help shown in one tab. Leaving the page drops it, which stops the work.
pub(crate) struct Help {
    pub kind: Kind,
    pub sources: Vec<Source>,
    pub found: Found,
    /// The model that answered, if one did.
    pub model: Option<String>,
    pub note: Option<String>,
    /// Prices, sizes and other details that the compared pages state about themselves.
    pub details: opensearch_docs::compare::ComparisonTable,
    cancel: Cancel,
}

impl Help {
    fn new(kind: Kind, sources: Vec<Source>, found: Found) -> Self {
        let (model, note, details, cancel) = Default::default();
        Self { kind, sources, found, model, note, details, cancel }
    }
}

impl Drop for Help {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The local models found the last time the user looked.
pub(crate) enum Models {
    Unknown,
    NotRunning,
    Installed(Vec<InstalledModel>),
}

fn task<'a>(kind: &'a Kind, sources: &'a [Source]) -> Option<Task<'a>> {
    Some(match kind {
        Kind::Answer(question) => Task::Answer { question, sources },
        Kind::Summarise => Task::Summarise(sources.first()?),
        Kind::Explain => Task::Explain(sources.first()?),
        Kind::Translate(language) => Task::Translate { page: sources.first()?, language },
        Kind::Compare => Task::Compare(sources),
    })
}

/// What can be said without a model.
fn quote(kind: &Kind, sources: &[Source]) -> Found {
    let Some(task) = task(kind, sources) else {
        return Found::Failed("There is no text to work with.".to_string());
    };
    match without_model(task) {
        Ok(Offline::Summary(points)) => Found::Points(points),
        Ok(Offline::Quotes(quotes)) => Found::Quotes(quotes),
        Ok(Offline::Table(table)) => Found::Table(table),
        Err(e) => Found::Failed(e.to_string()),
    }
}

/// Checks a model's reply against the pages it was given.
fn check(kind: &Kind, reply: &str, sources: &[Source]) -> Found {
    match kind {
        Kind::Answer(_) => Found::Answer(check_answer(reply, sources)),
        Kind::Compare => Found::Table(check_comparison(reply, sources)),
        _ => Found::Text(tidy_reply(reply)),
    }
}

impl OpenSearchApp {
    pub(super) fn help_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "ask" => self.ask(value.trim()),
            "page_help" => self.offer_page_help(),
            "help" => self.help_with_page(value),
            "compare_tabs" => self.compare_tabs(),
            "read_aloud" => self.read_aloud(),
            "help_stop" => {
                let page = self.tab_mut();
                if let Some(help) = &mut page.help {
                    help.cancel.cancel();
                    help.found = Found::Failed("Stopped.".to_string());
                }
                self.draw_help(self.tab().id);
            }
            "model_look" => self.look_for_models(),
            "model_use" => {
                self.settings.model = value.to_string();
                self.save_settings();
                self.redraw_own_pages();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn help_page(&self, name: &str) -> Option<String> {
        let tab = self.tab();
        Some(match name {
            "ask" => help::ask(
                &self.page_argument("q").unwrap_or_default(),
                tab.help.as_ref(),
                self.library.read().unwrap_or_else(PoisonError::into_inner).len(),
                &self.settings.model,
            ),
            "compare" => help::compare(tab.help.as_ref(), &self.settings.model),
            "model" => {
                let ram = total_ram();
                help::models(&self.models, &recommend(ram.unwrap_or(0), None), ram, &self.settings.model, tab.notice.as_deref())
            }
            _ => return None,
        })
    }

    fn ask(&mut self, question: &str) {
        if question.is_empty() {
            return self.open_page("ask", &[]);
        }
        self.open_page("ask", &[("q", question)]);
        let sources: Vec<Source> = {
            let library = self.library.read().unwrap_or_else(PoisonError::into_inner);
            let mut found: Vec<(String, String)> =
                library.near(question, MAX_SOURCES).into_iter().map(|r| (r.url, r.title)).collect();
            for result in library.search(question, MAX_SOURCES).results {
                if found.len() < MAX_SOURCES && !found.iter().any(|(url, _)| *url == result.url) {
                    found.push((result.url, result.title));
                }
            }
            found
                .into_iter()
                .filter_map(|(url, title)| {
                    let text = library.text(&url)?.to_string();
                    Some(Source { title, url, text })
                })
                .collect()
        };
        self.help_with(self.tab().id, Kind::Answer(question.to_string()), sources);
    }

    /// Reads the current page and shows what can be done with it.
    fn offer_page_help(&mut self) {
        let id = self.tab().id;
        self.read_page(id, move |app, page| {
            let title = if page.title.is_empty() { page.url.clone() } else { page.title };
            let source = Source { title, url: page.url, text: page.text };
            if let Some(tab) = app.tab_by_id(id) {
                tab.help = Some(Help::new(Kind::Summarise, vec![source], Found::Nothing));
            }
            app.draw_help(id);
        });
    }

    /// Runs `summarise`, `explain` or `translate:<language>` on the page already read.
    fn help_with_page(&mut self, what: &str) {
        let kind = match what.split_once(':').unwrap_or((what, "")) {
            ("explain", _) => Kind::Explain,
            ("translate", language) => Kind::Translate(language.trim().to_string()),
            _ => Kind::Summarise,
        };
        if let Some(sources) = self.tab().help.as_ref().map(|h| h.sources.clone()) {
            self.help_with(self.tab().id, kind, sources);
        }
    }

    /// Compares the websites open in other tabs, in a new tab.
    fn compare_tabs(&mut self) {
        let open: Vec<u64> = self
            .tabs
            .iter()
            .filter(|t| t.is_website() && !t.loading && (t.html.is_none() || t.article.is_some() || t.help.is_some()))
            .map(|t| t.id)
            .take(MAX_SOURCES)
            .collect();
        if open.len() < 2 {
            self.status = "Open at least two websites in tabs, then compare them.".to_string();
            return;
        }
        self.status.clear();
        self.new_tab(self.default_route(), COMPARE_PAGE);
        let id = self.tab().id;
        self.tab_mut().help = Some(Help::new(Kind::Compare, Vec::new(), Found::Working(String::new())));
        let pages = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        for (place, tab) in open.into_iter().enumerate() {
            let pages = pages.clone();
            self.read_page(tab, move |_, page| {
                pages.lock().unwrap_or_else(PoisonError::into_inner).push((place, page));
            });
        }
        self.spawn(async move {
            tokio::time::sleep(READING).await;
            let mut pages = std::mem::take(&mut *pages.lock().unwrap_or_else(PoisonError::into_inner));
            pages.sort_by_key(|(place, _)| *place);
            let details = tokio::task::spawn_blocking(move || {
                let html: Vec<(&str, &str)> = pages.iter().map(|(_, p)| (p.url.as_str(), p.html.as_str())).collect();
                let details = compare_pages(&html);
                (pages, details)
            });
            let Ok((pages, details)) = details.await else {
                return Box::new(move |app: &mut Self| app.found(id, Found::Failed("These pages could not be read.".into()))) as Job;
            };
            let sources =
                pages.into_iter().map(|(_, p)| Source { title: p.title, url: p.url, text: p.text }).collect();
            Box::new(move |app: &mut Self| {
                if app.tab_by_id(id).is_some_and(|t| t.help.is_some()) {
                    app.help_with(id, Kind::Compare, sources);
                    if let Some(help) = app.tab_by_id(id).and_then(|t| t.help.as_mut()) {
                        help.details = details;
                    }
                }
            }) as Job
        });
    }

    /// Does `kind` with `sources` and shows the outcome in `tab` as it arrives.
    fn help_with(&mut self, id: u64, kind: Kind, sources: Vec<Source>) {
        let model = self.settings.model.clone();
        let mut help = Help::new(kind.clone(), sources.clone(), Found::Working(String::new()));
        let cancel = help.cancel.clone();
        let asked = task(&kind, &sources).map(prompt);
        let client = (!model.is_empty()).then(|| OllamaClient::new(DEFAULT_URL));
        let request = match (asked, client) {
            (Some(Ok(prompt)), Some(Ok(client))) => {
                help.model = Some(model.clone());
                Some((prompt, client))
            }
            (Some(Err(e)), _) => {
                help.found = Found::Failed(e.to_string());
                None
            }
            _ => None,
        };
        let failed = matches!(help.found, Found::Failed(_));
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        tab.help = Some(help);
        self.draw_help(id);
        if failed {
            return;
        }
        let Some((prompt, client)) = request else {
            self.spawn_blocking(move || {
                let found = quote(&kind, &sources);
                Box::new(move |app| {
                    if !cancel.is_cancelled() {
                        app.found(id, found);
                    }
                })
            });
            return;
        };
        let report = self.reporter();
        self.spawn(async move {
            let (mut so_far, mut drawn) = (String::new(), Instant::now());
            let watched = cancel.clone();
            let reply = client
                .generate(&model, &prompt.system, &prompt.user, |piece| {
                    so_far.push_str(piece);
                    if drawn.elapsed() > REDRAW {
                        drawn = Instant::now();
                        let (text, cancel) = (so_far.clone(), watched.clone());
                        report(Box::new(move |app: &mut Self| {
                            if !cancel.is_cancelled() {
                                app.found(id, Found::Working(text));
                            }
                        }));
                    }
                }, &cancel)
                .await;
            let (found, note) = match reply {
                Ok(reply) => (check(&kind, &reply, &sources), None),
                Err(e) => (quote(&kind, &sources), Some(e.to_string())),
            };
            Box::new(move |app: &mut Self| {
                if cancel.is_cancelled() {
                    return;
                }
                if let (Some(note), Some(help)) = (note, app.tab_by_id(id).and_then(|t| t.help.as_mut())) {
                    help.model = None;
                    help.note = Some(note);
                }
                app.found(id, found);
            }) as Job
        });
    }

    fn found(&mut self, id: u64, found: Found) {
        if let Some(help) = self.tab_by_id(id).and_then(|t| t.help.as_mut()) {
            help.found = found;
            self.draw_help(id);
        }
    }

    fn draw_help(&mut self, id: u64) {
        let model = self.settings.model.clone();
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        if let (true, Some(help)) = (tab.is_website(), &tab.help) {
            let page = help::page(help, &model);
            tab.show_instead(page);
        }
        tab.needs_redraw = true;
    }

    /// Finds out which models Ollama has on this computer.
    fn look_for_models(&mut self) {
        self.open_page("model", &[]);
        let Ok(client) = OllamaClient::new(DEFAULT_URL) else {
            return;
        };
        self.spawn(async move {
            let models = match client.list_models().await {
                Ok(models) => Models::Installed(models),
                Err(_) => Models::NotRunning,
            };
            Box::new(move |app: &mut Self| {
                app.models = models;
                app.redraw_own_pages();
            }) as Job
        });
    }

    /// Reads the page aloud, or stops. Only voices on this computer are used, because the others
    /// send the text away.
    fn read_aloud(&mut self) {
        let id = self.tab().id;
        let article = self.tab().article.as_ref().map(|a| a.text.clone());
        self.read_page(id, move |app, page| {
            let text = article.unwrap_or_else(|| {
                let article = opensearch_docs::reader::extract_article(&page.url, &page.html);
                if article.word_count < 40 { page.text } else { article.text }
            });
            let pieces = serde_json::to_string(&speakable(&text)).unwrap_or_default();
            // The list of voices is empty the first time it is asked for.
            app.run_in_page(id, "try { speechSynthesis.getVoices().length } catch { 0 }", |_, _| {});
            app.spawn(async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                Box::new(move |app: &mut Self| {
                    app.run_in_page(id, &SPEAK.replace("__PIECES__", &pieces), |app, answer| {
                        app.status = match answer.trim_matches('"') {
                            "speaking" => "Reading aloud. Choose Read aloud again to stop.",
                            "stopped" => "Stopped reading aloud.",
                            _ => "This computer has no voice of its own to read with. You can add one in your system’s speech settings.",
                        }
                        .to_string();
                    });
                }) as Job
            });
        });
    }

    /// Runs a script in the website of `tab` and hands over what it returned, as JSON.
    pub(super) fn run_in_page(
        &mut self,
        tab: u64,
        script: &str,
        then: impl FnOnce(&mut Self, String) + Send + 'static,
    ) {
        let report = self.reporter();
        let then = std::sync::Mutex::new(Some(then));
        if let Some(webview) = self.webviews.get(tab, Pane::Web) {
            let _ = webview.evaluate_script_with_callback(script, move |answer| {
                if let Some(then) = then.lock().unwrap_or_else(PoisonError::into_inner).take() {
                    report(Box::new(move |app: &mut Self| then(app, answer)));
                }
            });
        }
    }
}

const SPEAK: &str = r#"(() => {
  try {
    if (speechSynthesis.speaking || speechSynthesis.pending) { speechSynthesis.cancel(); return 'stopped'; }
    const own = speechSynthesis.getVoices().filter((v) => v.localService);
    const language = (document.documentElement.lang || navigator.language || 'en').slice(0, 2).toLowerCase();
    const voice = own.find((v) => v.lang.toLowerCase().startsWith(language)) || own.find((v) => v.default) || own[0];
    if (!voice) return 'none';
    for (const piece of __PIECES__) {
      const words = new SpeechSynthesisUtterance(piece);
      words.voice = voice;
      words.lang = voice.lang;
      speechSynthesis.speak(words);
    }
    return 'speaking';
  } catch { return 'none'; }
})()"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_model_the_pages_are_quoted() {
        let source = Source {
            title: "Tides".into(),
            url: "https://a.example/".into(),
            text: "The tide at Dover turns twice a day. Boats wait outside the wall until the water rises.".into(),
        };
        let sources = [source];
        let Found::Quotes(quotes) = quote(&Kind::Answer("When does the tide turn at Dover?".into()), &sources) else {
            panic!("no quotes");
        };
        assert!(quotes[0].sentence.contains("twice a day"));
        assert!(matches!(quote(&Kind::Explain, &sources), Found::Failed(_)));
        assert!(matches!(quote(&Kind::Summarise, &[]), Found::Failed(_)));
    }
}
