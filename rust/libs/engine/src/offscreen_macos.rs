//! Metal export draws the GPUI scene into the encoder's own BGRA pixel buffer.
use anyhow::{Context as _, Result, bail};
use ffmpeg_next as ffmpeg;
use gpui::{DevicePixels, PlatformAtlas, PlatformHeadlessRenderer, Scene, Size, Window};
use gpui_platform_apple::metal_renderer::MetalHeadlessRenderer;
use image::RgbaImage;
use objc2_core_video::CVPixelBuffer;
use std::{cell::RefCell, ffi::c_void, ptr, rc::Rc, sync::Arc};

pub(super) struct VideoToolboxFrames {
    context: *mut ffmpeg::ffi::AVBufferRef,
    renderer: SharedRenderer,
}

// Public APIs only
impl VideoToolboxFrames {
    pub(super) fn new(video: &mut ffmpeg::encoder::video::Video) -> Result<Self> {
        let width = i32::try_from(video.width()).context("Export width is too large")?;
        let height = i32::try_from(video.height()).context("Export height is too large")?;
        let renderer = SharedRenderer(Rc::new(RefCell::new(MetalHeadlessRenderer::new()?)));
        // SAFETY: each successful allocation transfers one reference. The frames context
        // retains the device and the codec takes a separate reference to the pool.
        unsafe {
            let mut device = ptr::null_mut();
            let status = ffmpeg::ffi::av_hwdevice_ctx_create(
                &mut device,
                ffmpeg::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                ptr::null(),
                ptr::null_mut(),
                0,
            );
            if status < 0 {
                return Err(ffmpeg::Error::from(status)).context("Creating VideoToolbox device");
            }
            let context = ffmpeg::ffi::av_hwframe_ctx_alloc(device);
            ffmpeg::ffi::av_buffer_unref(&mut device);
            if context.is_null() {
                bail!("Could not allocate VideoToolbox frames");
            }
            let pool = Self { context, renderer };
            let frames = (*context).data.cast::<ffmpeg::ffi::AVHWFramesContext>();
            (*frames).format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX;
            (*frames).sw_format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_BGRA;
            (*frames).width = width;
            (*frames).height = height;
            let init_status = ffmpeg::ffi::av_hwframe_ctx_init(context);
            if init_status < 0 {
                return Err(ffmpeg::Error::from(init_status))
                    .context("Initializing BGRA VideoToolbox frames");
            }
            let codec_frames = ffmpeg::ffi::av_buffer_ref(context);
            if codec_frames.is_null() {
                bail!("Could not retain VideoToolbox frames for the encoder");
            }
            video.set_format(ffmpeg::format::Pixel::VIDEOTOOLBOX);
            (*video.as_mut_ptr()).hw_frames_ctx = codec_frames;
            Ok(pool)
        }
    }

    pub(super) fn renderer_factory(
        &self,
    ) -> impl Fn() -> Result<Option<Box<dyn PlatformHeadlessRenderer>>> + use<> {
        let renderer = self.renderer.clone();
        move || Ok(Some(Box::new(renderer.clone())))
    }

    pub(super) fn render(&self, window: &Window, frame: &mut ffmpeg::frame::Video) -> Result<()> {
        let size = window
            .viewport_size()
            .to_device_pixels(window.scale_factor());
        // SAFETY: the frame is newly allocated. On success, data[3] is the CVPixelBuffer
        // owned by this frame until FFmpeg releases the last reference.
        let target = unsafe {
            let raw = frame.as_mut_ptr();
            let status = ffmpeg::ffi::av_hwframe_get_buffer(self.context, raw, 0);
            if status < 0 {
                return Err(ffmpeg::Error::from(status)).context("Getting a VideoToolbox frame");
            }
            ptr::NonNull::new((*raw).data[3].cast::<CVPixelBuffer>())
                .context("VideoToolbox returned a frame without a pixel buffer")?
        };
        if size.width.0 != frame.width() as i32 || size.height.0 != frame.height() as i32 {
            bail!("Export canvas {size:?} does not match the encoder dimensions");
        }
        // SAFETY: the frame owns this buffer exclusively. Update the attachments on
        // every pool checkout, before Metal writes and VideoToolbox reads the pixels.
        unsafe {
            let status =
                av_vt_pixbuf_set_attachments(ptr::null_mut(), target.as_ptr(), frame.as_ptr());
            if status < 0 {
                return Err(ffmpeg::Error::from(status))
                    .context("Setting CoreVideo color metadata");
            }
            self.renderer
                .0
                .try_borrow_mut()?
                .render_to_pixel_buffer(window.rendered_scene(), target.as_ref())
        }
    }
}

impl Drop for VideoToolboxFrames {
    fn drop(&mut self) {
        // SAFETY: this is the pool's own reference, separate from the codec's.
        unsafe { ffmpeg::ffi::av_buffer_unref(&mut self.context) };
    }
}

// 窗口绘制文字和图片时写入的图集必须与导出渲染器使用同一个 Metal 设备和图集。
#[derive(Clone)]
struct SharedRenderer(Rc<RefCell<MetalHeadlessRenderer>>);

impl PlatformHeadlessRenderer for SharedRenderer {
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.borrow().sprite_atlas()
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        self.0.borrow_mut().render_scene(scene, size)
    }

    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<RgbaImage> {
        self.0.borrow_mut().render_scene_to_image(scene, size)
    }
}

// libavutil/hwcontext_videotoolbox.h is not included by ffmpeg-sys-next.
unsafe extern "C" {
    fn av_vt_pixbuf_set_attachments(
        log_context: *mut c_void,
        buffer: *mut CVPixelBuffer,
        source: *const ffmpeg::ffi::AVFrame,
    ) -> i32;
}
