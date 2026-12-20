//! Desksteer: a real-time computer-use loop for open models.
//!
//! Early development. The desktop is reached only through Cua Driver (MIT, installed separately); the model is any
//! OpenAI-compatible endpoint that accepts images.
//!
//! This crate is a port of the Python prototype in `prototype/desksteer/`, module by module:
//! [`engine`] (the model endpoint), [`grammar`] (the command language and the prompts), [`driver`] (the desktop),
//! [`policy`] (what is refused), [`agent_loop`] (the turn loop) and [`cli`] (the command line).
//! [`json`] and [`text`] hold what the prototype gets from Python itself.
//!
//! [`panel`] has no counterpart in the prototype: it is the logic of the floating window, as a state machine without
//! a window.

pub mod agent_loop;
pub mod cli;
pub mod driver;
pub mod engine;
pub mod grammar;
pub mod json;
pub mod panel;
pub mod policy;
pub mod text;
