//! Desksteer: a real-time computer-use loop for open models.
//!
//! Early development. The desktop is reached only through Cua Driver (MIT, installed separately); the model is any
//! OpenAI-compatible endpoint that accepts images.
//!
//! This crate is a port of the Python prototype in `prototype/desksteer/`, module by module:
//! [`engine`] (the model endpoint), [`grammar`] (the command language and the prompts), [`driver`] (the desktop),
//! [`policy`] (what is refused), [`compare`] (what is different since the start of the task), [`agent_loop`] (the
//! turn loop) and [`cli`] (the command line).
//! [`json`] and [`text`] hold what the prototype gets from Python itself.
//!
//! The rest has no counterpart in the prototype. [`panel`] is the logic of the floating window, as a state machine
//! without a window; [`session`] joins it to the loop on a worker thread; [`settings`] reads the app's settings file;
//! [`screen`] is the arithmetic of places on the screen; [`voice`] is what speech
//! becomes, without a microphone. The window itself is the `desksteer-app` binary, built only
//! with the `app` feature.

pub mod agent_loop;
pub mod cli;
pub mod compare;
pub mod driver;
pub mod engine;
pub mod grammar;
pub mod json;
pub mod panel;
pub mod policy;
pub mod screen;
pub mod session;
pub mod settings;
pub mod text;
pub mod voice;
