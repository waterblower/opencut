use anyhow::{Context as _, Result, bail};
use ffmpeg_next as ffmpeg;
use image::RgbaImage;
use std::path::Path;
use timeline::TimelineSettings;

#[cfg(target_os = "macos")]
const H264_ENCODER: &str = "h264_videotoolbox";
/// Software encoding, so export does not depend on the GPU vendor.
#[cfg(not(target_os = "macos"))]
const H264_ENCODER: &str = "libx264";

pub(crate) struct ExportEncoder {
    output: ffmpeg::format::context::Output,
    video: ffmpeg::encoder::Video,
    audio: ffmpeg::encoder::Audio,
    #[cfg(target_os = "macos")]
    frames: VideoToolboxFrames, // VideoToolbox 直接接收 BGRA，在硬件里转 YUV。
    #[cfg(not(target_os = "macos"))]
    scaler: ffmpeg::software::scaling::Context,
}

impl ExportEncoder {
    pub(crate) fn open(path: &Path, settings: TimelineSettings, bitrate: u64) -> Result<Self> {
        let mut output = ffmpeg::format::output(path).context("Opening export container")?;
        let global = output
            .format()
            .flags()
            .contains(ffmpeg::format::Flags::GLOBAL_HEADER);
        let codec = ffmpeg::encoder::find_by_name(H264_ENCODER)
            .context(format!("H.264 encoder {H264_ENCODER} is unavailable"))?;
        let mut video = ffmpeg::codec::context::Context::new_with_codec(codec)
            .encoder()
            .video()?;
        video.set_width(settings.width);
        video.set_height(settings.height);
        #[cfg(target_os = "macos")]
        let frames = VideoToolboxFrames::new(settings.width, settings.height)?;
        #[cfg(target_os = "macos")]
        {
            video.set_format(ffmpeg::format::Pixel::VIDEOTOOLBOX);
            // SAFETY: the codec context takes its own reference to the frames context.
            unsafe {
                (*video.as_mut_ptr()).hw_frames_ctx = ffmpeg::ffi::av_buffer_ref(frames.context);
            }
        }
        #[cfg(not(target_os = "macos"))]
        video.set_format(ffmpeg::format::Pixel::YUV420P);
        let fps = settings.frame_rate;
        video.set_time_base((fps.denominator as i32, fps.numerator as i32));
        video.set_frame_rate(Some((fps.numerator as i32, fps.denominator as i32)));
        video.set_bit_rate(usize::try_from(bitrate).context("Export bitrate is too large")?);
        video.set_max_b_frames(0);
        video.set_gop(
            ((f64::from(fps.numerator) / f64::from(fps.denominator)) * 2.0)
                .round()
                .clamp(1.0, i32::MAX as f64) as u32,
        );
        video.set_colorspace(ffmpeg::color::Space::BT709);
        video.set_color_range(ffmpeg::color::Range::MPEG);
        // SAFETY: this encoder exclusively owns its live codec context.
        unsafe {
            (*video.as_mut_ptr()).color_primaries = ffmpeg::ffi::AVColorPrimaries::AVCOL_PRI_BT709;
            (*video.as_mut_ptr()).color_trc =
                ffmpeg::ffi::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        }
        if global {
            video.set_flags(ffmpeg::codec::Flags::GLOBAL_HEADER);
        }
        #[cfg(target_os = "macos")]
        let options = {
            let mut options = ffmpeg::Dictionary::new();
            options.set("allow_sw", "1");
            options
        };
        #[cfg(not(target_os = "macos"))]
        let options = ffmpeg::Dictionary::new();
        let video = video
            .open_with(options)
            .context("Opening H.264 export encoder")?;
        {
            let mut stream = output.add_stream(codec)?;
            stream.set_time_base(video.time_base());
            stream.set_parameters(&video);
        }

        let aac =
            ffmpeg::encoder::find(ffmpeg::codec::Id::AAC).context("AAC encoder is unavailable")?;
        let mut audio = ffmpeg::codec::context::Context::new_with_codec(aac)
            .encoder()
            .audio()?;
        audio.set_rate(settings.audio_sample_rate as i32);
        audio.set_time_base((1, settings.audio_sample_rate as i32));
        audio.set_channel_layout(ffmpeg::ChannelLayout::STEREO);
        audio.set_format(ffmpeg::format::Sample::F32(
            ffmpeg::format::sample::Type::Planar,
        ));
        audio.set_bit_rate(192_000);
        if global {
            audio.set_flags(ffmpeg::codec::Flags::GLOBAL_HEADER);
        }
        let audio = audio.open_as(aac).context("Opening AAC export encoder")?;
        if audio.frame_size() == 0 {
            bail!("AAC encoder has no fixed frame size");
        }
        {
            let mut stream = output.add_stream(aac)?;
            stream.set_time_base(audio.time_base());
            stream.set_parameters(&audio);
        }
        output.write_header().context("Writing export header")?;
        #[cfg(target_os = "macos")]
        let encoder = Self {
            output,
            video,
            audio,
            frames,
        };
        #[cfg(not(target_os = "macos"))]
        let encoder = {
            let mut scaler = ffmpeg::software::scaling::Context::get(
                ffmpeg::format::Pixel::RGBA,
                settings.width,
                settings.height,
                ffmpeg::format::Pixel::YUV420P,
                settings.width,
                settings.height,
                ffmpeg::software::scaling::Flags::BILINEAR,
            )?;
            // SAFETY: scaler owns the context; FFmpeg returns a static coefficient table.
            unsafe {
                let matrix = ffmpeg::ffi::sws_getCoefficients(ffmpeg::ffi::SWS_CS_ITU709);
                if ffmpeg::ffi::sws_setColorspaceDetails(
                    scaler.as_mut_ptr(),
                    matrix,
                    1,
                    matrix,
                    0,
                    0,
                    1 << 16,
                    1 << 16,
                ) < 0
                {
                    bail!("Could not configure export BT.709 conversion");
                }
            }
            Self {
                output,
                video,
                audio,
                scaler,
            }
        };
        Ok(encoder)
    }

    pub(crate) fn video(&mut self, image: &RgbaImage, index: i64) -> Result<()> {
        if image.dimensions() != (self.video.width(), self.video.height()) {
            bail!(
                "Export renderer returned {}x{} pixels; expected {}x{}",
                image.width(),
                image.height(),
                self.video.width(),
                self.video.height(),
            );
        }
        let row = image.width() as usize * 4;
        // VideoToolbox 只接受 BGRA，拷贝时把 R/B 换回去。
        #[cfg(target_os = "macos")]
        let pixels = {
            let mut bgra = ffmpeg::frame::Video::new(
                ffmpeg::format::Pixel::BGRA,
                image.width(),
                image.height(),
            );
            let stride = bgra.stride(0);
            for y in 0..image.height() as usize {
                let source = &image.as_raw()[y * row..(y + 1) * row];
                let target = &mut bgra.data_mut(0)[y * stride..y * stride + row];
                for (to, from) in target.chunks_exact_mut(4).zip(source.chunks_exact(4)) {
                    to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
                }
            }
            bgra
        };
        #[cfg(not(target_os = "macos"))]
        let pixels = {
            let mut rgba = ffmpeg::frame::Video::new(
                ffmpeg::format::Pixel::RGBA,
                image.width(),
                image.height(),
            );
            let stride = rgba.stride(0);
            for y in 0..image.height() as usize {
                rgba.data_mut(0)[y * stride..y * stride + row]
                    .copy_from_slice(&image.as_raw()[y * row..(y + 1) * row]);
            }
            rgba
        };
        let mut frame = ffmpeg::frame::Video::empty();
        #[cfg(target_os = "macos")]
        self.frames.upload(&pixels, &mut frame)?;
        #[cfg(not(target_os = "macos"))]
        self.scaler
            .run(&pixels, &mut frame)
            .context("Converting export pixels")?;
        frame.set_pts(Some(index));
        frame.set_color_space(ffmpeg::color::Space::BT709);
        frame.set_color_range(ffmpeg::color::Range::MPEG);
        frame.set_color_primaries(ffmpeg::color::Primaries::BT709);
        frame.set_color_transfer_characteristic(ffmpeg::color::TransferCharacteristic::BT709);
        self.video
            .send_frame(&frame)
            .context("Encoding export video")?;
        self.drain_video(false)
    }

    pub(crate) fn audio(
        &mut self,
        samples: &[[f32; 2]],
        start: i64,
        total_samples: i64,
    ) -> Result<()> {
        let mut frame = ffmpeg::frame::Audio::new(
            self.audio.format(),
            samples.len(),
            ffmpeg::ChannelLayout::STEREO,
        );
        frame.set_rate(self.audio.rate());
        frame.set_pts(Some(start));
        for channel in 0..2 {
            for (index, sample) in samples.iter().enumerate() {
                frame.plane_mut::<f32>(channel)[index] = sample[channel];
            }
        }
        self.audio
            .send_frame(&frame)
            .context("Encoding export audio")?;
        self.drain_audio(false, total_samples)
    }

    pub(crate) fn finish(mut self, total_samples: i64) -> Result<()> {
        self.video.send_eof().context("Finishing video encoder")?;
        self.drain_video(true)?;
        self.audio.send_eof().context("Finishing audio encoder")?;
        self.drain_audio(true, total_samples)?;
        self.output
            .write_trailer()
            .context("Finishing export container")?;
        Ok(())
    }

    pub(crate) fn audio_frame_size(&self) -> u32 {
        self.audio.frame_size()
    }

    fn drain_video(&mut self, finishing: bool) -> Result<()> {
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match self.video.receive_packet(&mut packet) {
                Ok(()) => {
                    packet.set_stream(0);
                    if packet.duration() <= 0 {
                        packet.set_duration(1);
                    }
                    packet.rescale_ts(
                        self.video.time_base(),
                        self.output.stream(0).unwrap().time_base(),
                    );
                    packet
                        .write_interleaved(&mut self.output)
                        .context("Writing export video")?;
                }
                Err(ffmpeg::Error::Eof) => return Ok(()),
                Err(ffmpeg::Error::Other { errno })
                    if errno == ffmpeg::error::EAGAIN && !finishing =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error).context("Draining export video encoder"),
            }
        }
    }

    fn drain_audio(&mut self, finishing: bool, total_samples: i64) -> Result<()> {
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match self.audio.receive_packet(&mut packet) {
                Ok(()) => {
                    // 编码填充不延长容器时长；负 PTS 保留 AAC priming 信息。
                    if let Some(pts) = packet.pts() {
                        if pts >= total_samples {
                            continue;
                        }
                        if pts >= 0 {
                            packet.set_duration(packet.duration().min(total_samples - pts));
                        }
                    }
                    packet.set_stream(1);
                    packet.rescale_ts(
                        self.audio.time_base(),
                        self.output.stream(1).unwrap().time_base(),
                    );
                    packet
                        .write_interleaved(&mut self.output)
                        .context("Writing export audio")?;
                }
                Err(ffmpeg::Error::Eof) => return Ok(()),
                Err(ffmpeg::Error::Other { errno })
                    if errno == ffmpeg::error::EAGAIN && !finishing =>
                {
                    return Ok(());
                }
                Err(error) => return Err(error).context("Draining export audio encoder"),
            }
        }
    }
}

/// A pool of BGRA CVPixelBuffers that the VideoToolbox encoder reads directly.
#[cfg(target_os = "macos")]
struct VideoToolboxFrames {
    context: *mut ffmpeg::ffi::AVBufferRef,
}

// Private APIs only
#[cfg(target_os = "macos")]
impl VideoToolboxFrames {
    fn new(width: u32, height: u32) -> Result<Self> {
        // SAFETY: every FFmpeg reference created here is released on error or in Drop.
        unsafe {
            let mut device = std::ptr::null_mut();
            if ffmpeg::ffi::av_hwdevice_ctx_create(
                &mut device,
                ffmpeg::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            ) < 0
            {
                bail!("Could not create the VideoToolbox device");
            }
            let mut context = ffmpeg::ffi::av_hwframe_ctx_alloc(device);
            ffmpeg::ffi::av_buffer_unref(&mut device); // 帧上下文自己持有设备引用。
            if context.is_null() {
                bail!("Could not allocate VideoToolbox frames");
            }
            let frames = (*context).data as *mut ffmpeg::ffi::AVHWFramesContext;
            (*frames).format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX;
            (*frames).sw_format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_BGRA;
            (*frames).width = i32::try_from(width).context("Export width is too large")?;
            (*frames).height = i32::try_from(height).context("Export height is too large")?;
            if ffmpeg::ffi::av_hwframe_ctx_init(context) < 0 {
                ffmpeg::ffi::av_buffer_unref(&mut context);
                bail!("Could not initialize {width}x{height} BGRA VideoToolbox frames");
            }
            Ok(Self { context })
        }
    }

    /// Copies `bgra` into a pooled CVPixelBuffer held by `frame`.
    fn upload(
        &mut self,
        bgra: &ffmpeg::frame::Video,
        frame: &mut ffmpeg::frame::Video,
    ) -> Result<()> {
        // SAFETY: `frame` is empty, and both frames stay alive for the calls.
        unsafe {
            if ffmpeg::ffi::av_hwframe_get_buffer(self.context, frame.as_mut_ptr(), 0) < 0 {
                bail!("Could not get a VideoToolbox frame");
            }
            if ffmpeg::ffi::av_hwframe_transfer_data(frame.as_mut_ptr(), bgra.as_ptr(), 0) < 0 {
                bail!("Could not upload export pixels to VideoToolbox");
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for VideoToolboxFrames {
    fn drop(&mut self) {
        // SAFETY: `context` is the reference created in `new`.
        unsafe { ffmpeg::ffi::av_buffer_unref(&mut self.context) };
    }
}
