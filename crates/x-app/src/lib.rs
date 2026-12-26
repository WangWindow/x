#![forbid(unsafe_code)]
//! Argument parsing and command dispatch for the x archive utility.

mod cli;
mod display;
mod output;

pub use cli::{Cli, run};
