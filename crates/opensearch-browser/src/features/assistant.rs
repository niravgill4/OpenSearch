//! The assistant that carries out a task on websites with a local model. The model only
//! proposes steps. `Policy` allows, asks about or refuses each one.

use std::time::Duration;

use opensearch_assist::agent::{parse_action, prompt, script_for, Action, Decision, Observation, Policy, OBSERVE_SCRIPT};
use opensearch_assist::model::{Cancel, OllamaClient, DEFAULT_URL};

use super::Form;
use crate::app::{Job, OpenSearchApp};
use crate::pages::assistant;
use crate::tabs::{understand, Typed};

/// Works without scripts, so it answers through any connection.
const SEARCH_SITE: &str = "https://html.duckduckgo.com/html/";
const SETTLING: Duration = Duration::from_millis(1200);
/// How many times to look whether a page has loaded before using it as it is.
const LOOKS: u32 = 20;

/// One task under way or finished.
pub(crate) struct Assistant {
    pub task: String,
    /// What was done, in words.
    pub steps: Vec<String>,
    /// How it ended, once it has.
    pub outcome: Option<String>,
    /// A step that needs the user's agreement, and why.
    pub waiting: Option<(Action, Observation, String)>,
    /// The tab it works in.
    tab: u64,
    done: Vec<String>,
    policy: Policy,
    cancel: Cancel,
}

impl Assistant {
    pub fn is_working(&self) -> bool {
        self.outcome.is_none()
    }
}

impl Drop for Assistant {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The step in words, for the user.
pub(crate) fn describe(action: &Action, page: &Observation) -> String {
    let item = |id: u32| {
        page.element(id).map(|e| e.label.as_str()).filter(|l| !l.is_empty()).unwrap_or("an item without a name").to_string()
    };
    match action {
        Action::OpenPage { url } => format!("Open {url}"),
        Action::Search { query } => format!("Search the web for “{query}”"),
        Action::Click { selector_id } => format!("Press “{}”", item(*selector_id)),
        Action::Type { selector_id, text } => format!("Type “{text}” into “{}”", item(*selector_id)),
        Action::Scroll { .. } => "Scroll".to_string(),
        Action::Read => "Read the page".to_string(),
        Action::Finish { .. } => "Finish".to_string(),
    }
}

impl OpenSearchApp {
    pub(super) fn assistant_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "assist" => {
                let form = Form::read(value);
                self.start_assistant(form.text("task").trim(), form.text("start").trim());
            }
            "assist_allow" => {
                if let Some(assistant) = &mut self.assistant {
                    if let Some((action, page, _)) = assistant.waiting.take() {
                        assistant.policy.approve(&action, &page);
                        self.take_step(action, &page);
                    }
                }
            }
            "assist_refuse" => {
                if let Some(assistant) = &mut self.assistant {
                    if let Some((action, page, _)) = assistant.waiting.take() {
                        assistant.done.push(format!("{}: the user refused this", describe(&action, &page)));
                        self.look_at_page(0);
                    }
                }
            }
            "assist_stop" => self.end_assistant("You stopped it."),
            "assist_show" => self.show_assistant(),
            _ => return false,
        }
        true
    }

    pub(super) fn assistant_page(&self, name: &str) -> Option<String> {
        (name == "assistant")
            .then(|| assistant::assistant(self.assistant.as_ref(), &self.settings.model, self.tab().notice.as_deref()))
    }

    /// What the assistant has to say on the tab it works in, and whether it is asking.
    pub(crate) fn assistant_says(&self) -> Option<(String, bool)> {
        let assistant = self.assistant.as_ref().filter(|a| a.is_working() && a.tab == self.tab().id)?;
        Some(match &assistant.waiting {
            Some((action, page, why)) => (format!("The assistant wants to do this: {}. {why}", describe(action, page)), true),
            None => {
                let last = assistant.steps.last().map_or("Starting", String::as_str);
                (format!("The assistant is working. Last step: {last}"), false)
            }
        })
    }

    fn start_assistant(&mut self, task: &str, start: &str) {
        let here = self.tab().id;
        if task.is_empty() {
            return self.tell(here, "Say what the assistant should do.");
        }
        if self.settings.model.is_empty() {
            return self.tell(here, "The assistant needs a local model. Set one up first.");
        }
        let start = match (start, understand(start)) {
            ("", _) => SEARCH_SITE.to_string(),
            (_, Some(Typed::Address(url))) if crate::tabs::is_web_url(&url) => url,
            _ => return self.tell(here, "Type the address of a website to start on, or leave it empty."),
        };
        let mut policy = Policy::new(&start);
        policy.trust(SEARCH_SITE);
        self.new_tab(self.default_route(), &start);
        self.assistant = Some(Assistant {
            task: task.to_string(),
            steps: Vec::new(),
            outcome: None,
            waiting: None,
            tab: self.tab().id,
            done: Vec::new(),
            policy,
            cancel: Cancel::new(),
        });
        self.look_at_page(0);
    }

    /// Waits for the page to load, then asks the model what to do on it.
    fn look_at_page(&mut self, looks: u32) {
        let Some(cancel) = self.assistant.as_ref().map(|a| a.cancel.clone()) else {
            return;
        };
        self.spawn(async move {
            tokio::time::sleep(SETTLING).await;
            Box::new(move |app: &mut Self| {
                if cancel.is_cancelled() {
                    return;
                }
                let id = app.assistant.as_ref().map(|a| a.tab).unwrap_or_default();
                let Some(tab) = app.tab_by_id(id) else {
                    return app.end_assistant("Its tab was closed.");
                };
                if !tab.is_website() || tab.html.is_some() {
                    return app.end_assistant("The website could not be opened.");
                }
                if tab.loading && looks < LOOKS {
                    return app.look_at_page(looks + 1);
                }
                let (url, visit) = (tab.url().to_string(), tab.visit);
                app.run_in_page(id, OBSERVE_SCRIPT, move |app, answer| {
                    if cancel.is_cancelled() {
                        return;
                    }
                    match Observation::from_json(&url, &answer) {
                        // The page changed while it was being read.
                        _ if app.tab_by_id(id).is_some_and(|t| t.visit != visit) => app.look_at_page(0),
                        Ok(page) => app.ask_model(page),
                        Err(_) if looks < LOOKS => app.look_at_page(looks + 5),
                        Err(e) => app.end_assistant(&e.to_string()),
                    }
                });
            }) as Job
        });
    }

    fn ask_model(&mut self, page: Observation) {
        let Some(assistant) = &self.assistant else {
            return;
        };
        let (prompt, cancel) = (prompt(&assistant.task, &page, &assistant.done), assistant.cancel.clone());
        let model = self.settings.model.clone();
        let Ok(client) = OllamaClient::new(DEFAULT_URL) else {
            return;
        };
        self.spawn(async move {
            let mut action = Err(String::new());
            // Small models sometimes answer in the wrong form the first time.
            for _ in 0..2 {
                match client.generate(&model, &prompt.system, &prompt.user, |_| {}, &cancel).await {
                    Ok(reply) => action = parse_action(&reply).map_err(|e| e.to_string()),
                    Err(e) => {
                        action = Err(e.to_string());
                        break;
                    }
                }
                if action.is_ok() {
                    break;
                }
            }
            Box::new(move |app: &mut Self| {
                if cancel.is_cancelled() {
                    return;
                }
                match action {
                    Ok(action) => app.judge(action, page),
                    Err(e) => app.end_assistant(&e),
                }
            }) as Job
        });
    }

    fn judge(&mut self, action: Action, page: Observation) {
        let Some(assistant) = &mut self.assistant else {
            return;
        };
        match assistant.policy.decide(&action, &page) {
            Decision::Allow => self.take_step(action, &page),
            Decision::AskUser(why) => assistant.waiting = Some((action, page, why)),
            Decision::Refuse(why) => {
                let step = describe(&action, &page);
                self.end_assistant(&format!("It was not allowed to do this: {step}. {why}"));
            }
        }
    }

    /// Takes a step that was allowed, on the page it was judged on.
    fn take_step(&mut self, action: Action, page: &Observation) {
        let Some(assistant) = &mut self.assistant else {
            return;
        };
        let id = assistant.tab;
        if let Action::Finish { answer } = &action {
            return self.end_assistant(answer);
        }
        let step = describe(&action, page);
        assistant.steps.push(step.clone());
        let here = self.tab_by_id(id).map(|t| t.url().to_string());
        if here.as_deref() != Some(page.url.as_str()) {
            return self.look_at_page(0);
        }
        let address = match &action {
            Action::OpenPage { url } => Some(url.clone()),
            Action::Search { query } => {
                url::Url::parse_with_params(SEARCH_SITE, [("q", query)]).ok().map(String::from)
            }
            _ => None,
        };
        if let Some(address) = address {
            if !crate::tabs::is_web_url(&address) {
                return self.end_assistant("It tried to open something that is not a website.");
            }
            self.step_taken(step);
            return self.open_in(id, &address);
        }
        let Some(script) = script_for(&action) else {
            return self.step_taken(step);
        };
        let cancel = self.assistant.as_ref().map(|a| a.cancel.clone()).unwrap_or_default();
        self.run_in_page(id, &script, move |app, answer| {
            if cancel.is_cancelled() {
                return;
            }
            app.step_taken(match answer.trim_matches('"') {
                "ok" => step,
                _ => format!("{step}: this did not work"),
            });
        });
    }

    fn step_taken(&mut self, step: String) {
        if let Some(assistant) = &mut self.assistant {
            assistant.done.push(step);
            self.look_at_page(0);
        }
    }

    fn end_assistant(&mut self, outcome: &str) {
        if let Some(assistant) = self.assistant.as_mut().filter(|a| a.is_working()) {
            assistant.cancel.cancel();
            assistant.waiting = None;
            assistant.outcome = Some(outcome.to_string());
            self.show_assistant();
        }
    }

    /// Shows the task, its steps and its outcome in a tab of their own.
    fn show_assistant(&mut self) {
        match self.tabs.iter().position(|t| t.url() == "opensearch://assistant") {
            Some(at) => {
                self.active = at;
                self.redraw_own_pages();
            }
            None => self.new_tab(self.default_route(), "opensearch://assistant"),
        }
    }
}
