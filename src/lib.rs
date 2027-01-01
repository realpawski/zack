//! Zack: file search and quick settings for Windows.

#![allow(clippy::chunks_exact_to_as_chunks)] // pixels read better as plain slices

pub mod config;
pub mod discord;
pub mod engine;
pub mod http;
pub mod index;
pub mod install;
pub mod lyrics;
pub mod rec;
pub mod sys;
pub mod text;
pub mod ui;
pub mod update;
