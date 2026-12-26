//! Reads a media file into a `MediaAsset`: its kind, duration, size, frame rate and codec.
use anyhow::{Context as _, Result, bail};
use ffmpeg::media::Type;
use ffmpeg::{codec, format};
use ffmpeg_next as ffmpeg;
use media_backend::Rotation;
use std::fs;
use std::path::Path;
use timeline::{Asset, FrameRate, ImageAsset, MediaAsset};
use ulid::Ulid;

pub fn probe_media_asset(path: &Path) -> Result<Asset> {
    if is_image_path(path) {
        probe_image(path, Ulid::from(0))
    } else if is_audio_path(path) {
        probe_audio(path, Ulid::from(0))
    } else if is_video_path(path) {
        probe_video(path, Ulid::from(0))
    } else {
        bail!("unsupported media file: {}", path.display());
    }
}

/// Duration of an audio or video file in seconds. Never inspects the picture, so a video
/// that cannot be displayed still reports its duration.
pub fn probe_media_duration(path: &Path) -> Result<f64> {
    ffmpeg::init().context("could not initialize FFmpeg")?;
    let input =
        format::input(path).with_context(|| format!("could not inspect {}", path.display()))?;
    let stream = input
        .streams()
        .best(Type::Audio)
        .or_else(|| input.streams().best(Type::Video))
        .with_context(|| format!("{} has no audio or video stream", path.display()))?;
    let duration = media_duration(&input, &stream);
    validate_duration(path, duration)?;
    Ok(duration)
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "ico"
            )
        })
}

pub fn is_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi"
            )
        })
}

pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "aac" | "flac" | "m4a" | "mp3" | "ogg" | "wav"
            )
        })
}

fn probe_video(path: &Path, id: Ulid) -> Result<Asset> {
    ffmpeg::init().context("could not initialize FFmpeg")?;
    let input =
        format::input(path).with_context(|| format!("could not inspect {}", path.display()))?;
    let stream = input
        .streams()
        .best(Type::Video)
        .with_context(|| format!("{} has no video stream", path.display()))?;
    let context = codec::context::Context::from_parameters(stream.parameters())
        .context("could not inspect video parameters")?;
    let decoder = context
        .decoder()
        .video()
        .context("could not inspect video decoder")?;
    let (width, height) =
        Rotation::from_stream(&stream)?.displayed_size(decoder.width(), decoder.height());
    let source_frame_rate = frame_rate_from_ffmpeg(stream.avg_frame_rate()).unwrap_or_default();
    let framerate = source_frame_rate.frames_per_second();
    let duration = media_duration(&input, &stream);
    validate_duration(path, duration)?;
    if duration < 1.0 / 30.0 {
        bail!("{} is shorter than one frame", path.display());
    }

    Ok(Asset::Video(MediaAsset {
        id,
        path: canonical_path(path),
        name: media_name(path),
        duration,
        width,
        height,
        framerate,
        frame_rate_numerator: source_frame_rate.numerator,
        frame_rate_denominator: source_frame_rate.denominator,
        codec: stream.parameters().id().name().to_string(),
        has_audio: input.streams().best(Type::Audio).is_some(),
    }))
}

fn probe_image(path: &Path, id: Ulid) -> Result<Asset> {
    let (width, height) = ::image::image_dimensions(path)
        .with_context(|| format!("could not inspect {}", path.display()))?;
    let codec = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_uppercase())
        .unwrap_or_else(|| "IMAGE".to_string());

    Ok(Asset::Image(ImageAsset {
        id,
        path: canonical_path(path),
        name: media_name(path),
        width,
        height,
        codec,
    }))
}

fn probe_audio(path: &Path, id: Ulid) -> Result<Asset> {
    ffmpeg::init().context("could not initialize FFmpeg")?;
    let input =
        format::input(path).with_context(|| format!("could not inspect {}", path.display()))?;
    let stream = input
        .streams()
        .best(Type::Audio)
        .with_context(|| format!("{} has no audio stream", path.display()))?;
    let duration = media_duration(&input, &stream);
    validate_duration(path, duration)?;

    Ok(Asset::Audio(MediaAsset {
        id,
        path: canonical_path(path),
        name: media_name(path),
        duration,
        width: 0,
        height: 0,
        framerate: 0.0,
        frame_rate_numerator: 0,
        frame_rate_denominator: 0,
        codec: stream.parameters().id().name().to_string(),
        has_audio: true,
    }))
}

fn media_duration(input: &format::context::Input, stream: &format::stream::Stream<'_>) -> f64 {
    if input.duration() > 0 {
        input.duration() as f64 / ffmpeg::ffi::AV_TIME_BASE as f64
    } else if stream.duration() > 0 {
        stream.duration() as f64 * rational_to_f64(stream.time_base()).unwrap_or(0.0)
    } else {
        0.0
    }
}

fn validate_duration(path: &Path, duration: f64) -> Result<()> {
    if !duration.is_finite() || duration <= 0.0 {
        bail!("could not determine duration of {}", path.display());
    }
    Ok(())
}

fn canonical_path(path: &Path) -> std::path::PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn media_name(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn rational_to_f64(value: ffmpeg::Rational) -> Option<f64> {
    let denominator = value.denominator();
    (denominator != 0).then(|| value.numerator() as f64 / denominator as f64)
}

fn frame_rate_from_ffmpeg(value: ffmpeg::Rational) -> Option<FrameRate> {
    let numerator = u32::try_from(value.numerator()).ok()?;
    let denominator = u32::try_from(value.denominator()).ok()?;
    (numerator > 0 && denominator > 0).then(|| FrameRate::new(numerator, denominator))
}
