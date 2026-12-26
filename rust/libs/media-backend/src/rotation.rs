use anyhow::{Context, Result, bail};
use ffmpeg_next::{
    ffi::av_display_rotation_get, format::stream::Stream, packet::side_data::Type as PacketSideData,
};

/// Clockwise rotation that brings a decoded picture upright.
/// The discriminant counts quarter turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Rotation {
    None = 0,
    Clockwise90 = 1,
    Clockwise180 = 2,
    Clockwise270 = 3,
}

// Public APIs only
impl Rotation {
    /// The display matrix takes precedence over the legacy `rotate` tag.
    /// Angles that are not a multiple of 90 degrees are errors.
    pub fn from_stream(stream: &Stream) -> Result<Self> {
        for side_data in stream.side_data() {
            if side_data.kind() == PacketSideData::DisplayMatrix {
                return Self::from_display_matrix(side_data.data());
            }
        }
        match stream.metadata().get("rotate") {
            Some(value) => {
                let clockwise_degrees = value
                    .parse::<f64>()
                    .context("reading video rotation metadata")?;
                Self::from_clockwise_degrees(clockwise_degrees)
            }
            None => Ok(Self::None),
        }
    }

    /// Size on screen of a picture stored as `width` x `height`.
    pub fn displayed_size<T>(self, width: T, height: T) -> (T, T) {
        match self {
            Self::None | Self::Clockwise180 => (width, height),
            Self::Clockwise90 | Self::Clockwise270 => (height, width),
        }
    }

    pub(crate) fn from_display_matrix(data: &[u8]) -> Result<Self> {
        if data.len() < 36 {
            bail!("video display matrix is truncated");
        }
        // Copy to aligned storage instead of casting an arbitrary byte slice.
        let mut matrix = [0_i32; 9];
        for (index, entry) in matrix.iter_mut().enumerate() {
            let mut bytes = [0_u8; 4];
            bytes.copy_from_slice(&data[index * 4..index * 4 + 4]);
            *entry = i32::from_ne_bytes(bytes);
        }
        // SAFETY: matrix contains exactly nine aligned i32 values, alive for this call.
        let counterclockwise_degrees = unsafe { av_display_rotation_get(matrix.as_ptr()) };
        let rotation = Self::from_clockwise_degrees(-counterclockwise_degrees)?;
        // FFmpeg reads a horizontal flip as 180 degrees; rotating would show it upside down.
        let determinant = i64::from(matrix[0]) * i64::from(matrix[4])
            - i64::from(matrix[1]) * i64::from(matrix[3]);
        if rotation != Self::None && determinant < 0 {
            bail!("Mirrored video is not supported: display matrix {matrix:?}");
        }
        Ok(rotation)
    }
}

// Private APIs only
impl Rotation {
    fn from_clockwise_degrees(degrees: f64) -> Result<Self> {
        if !degrees.is_finite() {
            bail!("video has no valid display rotation");
        }
        let quarter_turns = (degrees / 90.0).round();
        if (degrees - quarter_turns * 90.0).abs() > ANGLE_TOLERANCE_DEGREES {
            bail!(
                "Video rotation must be a multiple of 90 degrees, but it is {degrees} degrees clockwise"
            );
        }
        match quarter_turns.rem_euclid(4.0) as u32 {
            0 => Ok(Self::None),
            1 => Ok(Self::Clockwise90),
            2 => Ok(Self::Clockwise180),
            3 => Ok(Self::Clockwise270),
            other => bail!("invalid number of video quarter turns: {other}"),
        }
    }
}

const ANGLE_TOLERANCE_DEGREES: f64 = 0.01; // 吸收显示矩阵 16.16 定点数的取整误差。
