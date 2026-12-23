//! The "Model" form of the set-up page as a state machine: inputs in, effects and a view out. It is to the set-up
//! page what [`crate::panel`] is to the floating window.
//!
//! Nothing here draws, reads a file, asks a keychain or sends a request. The session ([`crate::session`]) does what
//! the returned [`Effect`]s say and reports what came of it as an [`Input`]; the window draws [`Form::view`].
//!
//! The window keeps the three fields (Address, Model name, Key) and the checkbox for relaxed limits; the form does
//! not follow every keystroke. What they hold comes in with each input as a [`Typed`], and when the form itself
//! changes one of them (the hosted model was chosen, a key was saved) it says so once, with [`Form::take_fill`].
//!
//! A key that was typed is in the form only for the length of one step: it goes out in an effect and is kept
//! nowhere here. No sentence of the form carries one.

use crate::engine::{is_endpoint, DEFAULT_ENDPOINT};
use crate::keys::{account_of, key_from, KeyFrom};
use crate::panel::words;
use crate::policy::Limits;
use crate::settings::{Settings, HOSTED_ENDPOINT, HOSTED_MODEL};

/// Whose model: the two choices of the pop-up, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// the hosted model: its address and its name are known
    Hosted,
    /// any endpoint: the person enters the address and the name
    Own,
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Choice::Hosted => words::HOSTED_CHOICE,
            Choice::Own => words::OWN_CHOICE,
        }
    }
}

/// What the three fields hold at the moment something is pressed, and whether "Relaxed limits" is ticked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    pub endpoint: String,
    pub model: String,
    pub key: String,
    pub relaxed: bool,
}

/// What is set at the moment the form opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// the settings file: what it sets (`Ok(None)`: there is no file; `Err`: there is one that cannot be used, and
    /// the sentence that says why)
    pub file: Result<Option<Settings>, String>,
    /// `DESKSTEER_ENDPOINT` and `DESKSTEER_MODEL`, each when it is set and not empty
    pub endpoint: Option<String>,
    pub model: Option<String>,
    /// `DESKSTEER_API_KEY` is set and not empty
    pub key: bool,
    /// what the last task that was asked for found wrong with the settings, if anything
    pub told: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// the page opens, or everything was looked at again
    Open(Start),
    /// the pop-up
    Choose(Choice, Typed),
    /// the person left a field
    Left(Typed),
    Save(Typed),
    Test(Typed),
    Forget(Typed),
    /// what came of a save (`Ok(true)`: a key was put in the keychain as well)
    Saved(Result<bool, String>),
    /// what came of the test with this number
    Tested { test: u64, result: Result<(), String> },
    Forgot(Result<(), String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// write the two and the limits to the settings file, then keep the key (when one was typed) for the endpoint
    Save { endpoint: String, model: String, limits: Limits, key: Option<String> },
    /// send the test request with these values, off the window's thread; `key`: the one that was typed (`None`: the
    /// one that a task would be sent with)
    Test { test: u64, endpoint: String, model: String, key: Option<String> },
    /// keep no key for the endpoint any more
    Forget { endpoint: String },
}

/// A change to the fields, to be made once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fill {
    /// what Address and Model name are to show
    pub fields: Option<(String, String)>,
    /// empty the key field
    pub clear_key: bool,
    /// tick "Relaxed limits", or clear it (`None`: leave it as the person has it)
    pub relaxed: Option<bool>,
}

/// Everything the form shows besides what is typed into its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormView {
    pub choice: Choice,
    /// Address and Model name can be edited (the hosted model's are fixed)
    pub editable: bool,
    /// the key field can be used (not when the settings file says where the key comes from)
    pub key_editable: bool,
    /// what the empty key field says
    pub key_placeholder: &'static str,
    /// the line under the key field ("": none)
    pub key_note: String,
    /// "Forget key" can be pressed: a key is kept for the address
    pub forget: bool,
    /// a test is on its way: "Test" cannot be pressed
    pub testing: bool,
    /// the sentence next to the buttons ("": none), and whether it says that something is wrong
    pub says: String,
    pub wrong: bool,
}

/// The form's state. `step` is the only way in.
pub struct Form {
    choice: Choice,
    endpoint: String,
    model: String,
    /// what the person had entered as their own endpoint before choosing the hosted model
    own: Option<(String, String)>,
    /// "Relaxed limits" is ticked
    relaxed: bool,
    key_from: KeyFrom,
    says: String,
    wrong: bool,
    /// the test that is on its way
    testing: Option<u64>,
    /// how many tests were asked for so far
    tests: u64,
    fill: Option<Fill>,
}

impl Default for Form {
    fn default() -> Form {
        Form::new()
    }
}

/// The address and the name are the hosted model's.
fn is_hosted(endpoint: &str, model: &str) -> bool {
    account_of(endpoint) == account_of(HOSTED_ENDPOINT) && model.trim() == HOSTED_MODEL
}

impl Form {
    /// The hosted model, nothing saved, nothing said: what a first start shows until [`Input::Open`] says more.
    pub fn new() -> Form {
        Form {
            choice: Choice::Hosted,
            endpoint: HOSTED_ENDPOINT.to_string(),
            model: HOSTED_MODEL.to_string(),
            own: None,
            relaxed: false,
            key_from: KeyFrom::Keychain,
            says: String::new(),
            wrong: false,
            testing: None,
            tests: 0,
            fill: None,
        }
    }

    /// The address in the form: the one a key is kept for.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// "Relaxed limits" is ticked, as far as the form knows.
    pub fn relaxed(&self) -> bool {
        self.relaxed
    }

    /// The change to the fields that is due, handed over once.
    pub fn take_fill(&mut self) -> Option<Fill> {
        self.fill.take()
    }

    fn say(&mut self, sentence: impl Into<String>, wrong: bool) {
        (self.says, self.wrong) = (sentence.into(), wrong);
    }

    fn show_fields(&mut self) {
        self.fill.get_or_insert_with(Fill::default).fields = Some((self.endpoint.clone(), self.model.clone()));
    }

    /// Take over what the fields hold. The hosted model's address and name are not the person's to change.
    fn take(&mut self, typed: &Typed) {
        self.relaxed = typed.relaxed;
        if self.choice == Choice::Own {
            (self.endpoint, self.model) = (typed.endpoint.trim().to_string(), typed.model.trim().to_string());
        }
    }

    /// The key that was typed, when the field is one that can be typed into and something is in it.
    fn typed_key(&self, typed: &Typed) -> Option<String> {
        let key = typed.key.trim();
        (self.key_editable() && !key.is_empty()).then(|| key.to_string())
    }

    fn key_editable(&self) -> bool {
        matches!(self.key_from, KeyFrom::Keychain | KeyFrom::Environment)
    }

    /// What is wrong with the address or the name, if anything: said before anything is written or sent.
    fn fault(&self) -> Option<&'static str> {
        if !is_endpoint(&self.endpoint) {
            Some(words::BAD_ADDRESS)
        } else if self.model.is_empty() {
            Some(words::NO_MODEL_NAME)
        } else {
            None
        }
    }

    fn open(&mut self, start: Start) {
        let file = start.file.as_ref().ok().and_then(Option::as_ref);
        // what is in effect: the file's, else the environment's
        let endpoint = file.and_then(|s| s.endpoint.clone()).or(start.endpoint);
        let model = file.and_then(|s| s.model.clone()).or(start.model);
        (self.endpoint, self.model) = if start.file.is_ok() && endpoint.is_none() && model.is_none() {
            // nothing is set anywhere: the hosted model is the offer
            (HOSTED_ENDPOINT.to_string(), HOSTED_MODEL.to_string())
        } else {
            (endpoint.unwrap_or_else(|| DEFAULT_ENDPOINT.to_string()), model.unwrap_or_default())
        };
        self.choice = if is_hosted(&self.endpoint, &self.model) { Choice::Hosted } else { Choice::Own };
        self.own = None;
        // off unless a settings file that can be used says otherwise
        self.relaxed = file.is_some_and(|settings| settings.limits == Limits::Relaxed);
        self.key_from = match file {
            Some(settings) => key_from(settings, start.key),
            None if start.key => KeyFrom::Environment,
            None => KeyFrom::Keychain,
        };
        self.testing = None;
        match (&start.file, start.told) {
            (Err(why), _) => self.say(why.clone(), true),
            (_, Some(told)) => self.say(told, true),
            (Ok(None), _) => self.say(words::NOT_SAVED_YET, false),
            _ => self.say("", false),
        }
        self.fill = Some(self.as_saved());
    }

    /// The fields and the checkbox as the form has them, and no key.
    fn as_saved(&self) -> Fill {
        Fill { fields: Some((self.endpoint.clone(), self.model.clone())), clear_key: true, relaxed: Some(self.relaxed) }
    }

    fn choose(&mut self, choice: Choice, typed: &Typed) {
        self.take(typed);
        match (self.choice, choice) {
            (Choice::Own, Choice::Hosted) => {
                self.own = Some((self.endpoint.clone(), self.model.clone()));
                (self.endpoint, self.model) = (HOSTED_ENDPOINT.to_string(), HOSTED_MODEL.to_string());
                self.show_fields();
            }
            (Choice::Hosted, Choice::Own) => {
                // back to what the person had typed; without that the fields stay as they are, to be typed over
                if let Some((endpoint, model)) = self.own.take() {
                    (self.endpoint, self.model) = (endpoint, model);
                    self.show_fields();
                }
            }
            _ => return,
        }
        self.choice = choice;
        self.say("", false);
    }

    /// Take one input; do what the effects say, then draw [`Form::view`].
    pub fn step(&mut self, input: Input) -> Vec<Effect> {
        let mut out = Vec::new();
        match input {
            Input::Open(start) => self.open(start),
            Input::Choose(choice, typed) => self.choose(choice, &typed),
            Input::Left(typed) => self.take(&typed),
            Input::Save(typed) => {
                self.take(&typed);
                match self.fault() {
                    Some(fault) => self.say(fault, true),
                    None => {
                        let limits = if self.relaxed { Limits::Relaxed } else { Limits::Standard };
                        out.push(Effect::Save { endpoint: self.endpoint.clone(), model: self.model.clone(), limits, key: self.typed_key(&typed) });
                    }
                }
            }
            Input::Test(typed) => {
                self.take(&typed);
                match self.fault() {
                    Some(fault) => self.say(fault, true),
                    None => {
                        self.tests += 1;
                        self.testing = Some(self.tests);
                        self.say(words::TESTING, false);
                        out.push(Effect::Test { test: self.tests, endpoint: self.endpoint.clone(), model: self.model.clone(), key: self.typed_key(&typed) });
                    }
                }
            }
            Input::Forget(typed) => {
                self.take(&typed);
                if self.key_editable() {
                    out.push(Effect::Forget { endpoint: self.endpoint.clone() });
                }
            }
            Input::Saved(Ok(with_key)) => {
                self.say(if with_key { words::SAVED_WITH_KEY } else { words::SAVED }, false);
                // the fields show what was written (without the space around it), and a key that was typed is gone
                // from the window
                self.fill = Some(self.as_saved());
            }
            Input::Saved(Err(why)) | Input::Forgot(Err(why)) => self.say(why, true),
            Input::Forgot(Ok(())) => self.say(words::KEY_FORGOTTEN, false),
            Input::Tested { test, result } => {
                // an answer to a test that is not the last one asked for says nothing about what the form shows now
                if self.testing == Some(test) {
                    self.testing = None;
                    match result {
                        Ok(()) => self.say(words::CONNECTED, false),
                        Err(why) => self.say(why, true),
                    }
                }
            }
        }
        out
    }

    /// `stored`: the keychain keeps a key for the address in the form.
    pub fn view(&self, stored: bool) -> FormView {
        let key_editable = self.key_editable();
        let key_note = match (&self.key_from, self.choice) {
            (KeyFrom::File(path), _) => words::key_from_file(path),
            (KeyFrom::Variable(name), _) => words::key_from_variable(name),
            (KeyFrom::Environment, _) => words::KEY_FROM_ENVIRONMENT.to_string(),
            (KeyFrom::Keychain, Choice::Hosted) => words::HOSTED_KEY_NOTE.to_string(),
            (KeyFrom::Keychain, Choice::Own) => String::new(),
        };
        FormView {
            choice: self.choice,
            editable: self.choice == Choice::Own,
            key_editable,
            key_placeholder: match (key_editable, stored, self.choice) {
                (false, _, _) => "",
                (_, true, _) => words::KEY_STORED,
                (_, _, Choice::Hosted) => words::KEY_EMPTY_HOSTED,
                (_, _, Choice::Own) => words::KEY_EMPTY_OWN,
            },
            key_note,
            forget: key_editable && stored,
            testing: self.testing.is_some(),
            says: self.says.clone(),
            wrong: self.wrong,
        }
    }
}
