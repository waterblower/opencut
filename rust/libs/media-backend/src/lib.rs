//! Synchronous native decoding. Callers own execution, scheduling, and presentation.
//!
//! Returns native frames and PCM; the application prepares images for rendering.

mod audio;
mod audio_backend;
mod media_info;
mod rotation;
mod time;
mod video;
mod video_backend;
#[cfg(target_os = "macos")]
mod videotoolbox;

pub use audio::{AudioDecoder, AudioSamples, PcmFormat};
pub use audio_backend::AudioBackend;
pub use media_info::MediaInfo;
pub use rotation::Rotation;
pub use time::MediaTime;
pub use video::{VideoDecoder, VideoFrame};
pub use video_backend::VideoBackend;
