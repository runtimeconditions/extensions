//! The Rust binding emitter: turns a normalized Runtime Conditions binding model
//! into a Rust crate. CONTRACT.md records the rules it follows.

pub mod cli;
pub mod dependencies;
pub mod diagnostics;
pub mod examples;
pub mod metadata;
pub mod model;
pub mod naming;
pub mod plan;
pub mod reference;
pub mod source;
pub mod target;
pub mod templates;
pub mod verification;
pub mod yamlio;
