//! Runola's engine: capture two audio tracks, keep meetings as plain files,
//! transcribe them and turn rough notes into finished ones. No UI lives here.

pub mod audio;
pub mod capture;
pub mod config;
pub mod detect;
pub mod notes;
pub mod pipeline;
pub mod playback;
pub mod speakers;
pub mod store;
pub mod stt;
