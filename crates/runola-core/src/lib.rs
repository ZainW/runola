//! Runola's engine: capture two audio tracks, keep meetings as plain files,
//! transcribe them and turn rough notes into finished ones. No UI lives here.

pub mod action_items;
pub mod api;
pub mod assistants;
pub mod audio;
pub mod capture;
pub mod config;
pub mod control;
pub mod detect;
pub mod doc;
pub mod export;
pub mod fsx;
pub mod import;
pub mod jobs;
pub mod keys;
pub mod notes;
pub mod overview;
pub mod paths;
pub mod people;
pub mod pipeline;
pub mod playback;
pub mod retention;
pub mod search;
pub mod speakers;
pub mod store;
pub mod stt;
pub mod time_left;
pub mod trash;
pub mod update;

// This comment exercises the warm CI cache after a source-only change.
