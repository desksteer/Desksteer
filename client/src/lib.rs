//! Desksteer: a real-time computer-use loop for open models.
//!
//! Early development. The desktop is reached only through Cua Driver (MIT; inside the app in release builds, else
//! installed separately); the model is any OpenAI-compatible endpoint that accepts images.
//!
//! This crate is a port of the Python prototype in `prototype/desksteer/`, module by module:
//! [`engine`] (the model endpoint), [`grammar`] (the command language and the prompts), [`driver`] (the desktop),
//! [`policy`] (what is refused), [`compare`] (what is different since the start of the task), [`agent_loop`] (the
//! turn loop) and [`cli`] (the command line).
//! [`json`] and [`text`] hold what the prototype gets from Python itself.
//!
//! The rest has no counterpart in the prototype. [`panel`] is the logic of the floating window, as a state machine
//! without a window; [`session`] joins it to the loop on a worker thread; [`settings`] reads the app's settings file
//! and writes the two members the set-up page sets; [`setup`] is the logic of that page's "Model" form; [`keys`] is
//! where a key is kept and which one a request is sent with; [`screen`] is the arithmetic of places on the screen;
//! [`voice`] is what speech becomes, without a microphone; [`early`] finds the first step in a sentence that is not finished yet; [`instant`] is the short list of requests that are one command
//! and need no model; [`short`] is one short question before the loop for a request that is one action on one listed
//! element, and one after it. The window itself is the `desksteer-app` binary, built only
//! with the `app` feature.

pub mod agent_loop;
pub mod cli;
pub mod compare;
pub mod driver;
pub mod early;
pub mod engine;
pub mod grammar;
pub mod instant;
pub mod json;
pub mod keys;
pub mod panel;
pub mod policy;
pub mod screen;
pub mod session;
pub mod settings;
pub mod setup;
pub mod short;
pub mod text;
pub mod voice;
