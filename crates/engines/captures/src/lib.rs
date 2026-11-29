//! The capture engine: the desktop's own frames, encoded once into the file a
//! recording is and into the replay buffer that keeps the last half minute
//! ready to clip, and the sound a recording takes from the machine or a
//! microphone.
//!
//! A recorder is fed the desktop's frames — what the compositor draws, read
//! back from it — and encodes them once with the shared media stack, in the
//! most compatible codec this machine can run
//! ([`tilo_callstream::recording_encoder`]). While it records, the access
//! units go into a file ([`tilo_callstream::mp4_recording`]); always, they
//! also go into the replay buffer, which keeps the last half minute encoded so
//! "clip what just happened" needs no second encode and no waiting.
//!
//! The replay buffer is bounded in frames and in bytes and always starts at a
//! keyframe: a clip that began in the middle of a group of pictures could not
//! be decoded.
//!
//! What the studio shows and what the person chooses are not here: the engine
//! records what it is handed, and the session's capture studio decides what to
//! hand it.

pub mod audio;
mod recorder;

pub use recorder::{
    Frame, REPLAY_BYTES, REPLAY_FPS, REPLAY_FRAMES, REPLAY_SECONDS, Recorder, Settings, State,
    Unfinished, extension,
};
