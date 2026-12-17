//! Library part of the `kervan` CLI (the binary is a thin wrapper; tests use this directly).
#![forbid(unsafe_code)]

pub mod codegen;
pub mod commands;
pub mod config;
pub mod guide;
pub mod introspect;
pub mod new;
pub mod relations;
pub mod structs;
