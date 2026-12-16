// OpenCut extension to the pinned GPUI Metal backend.
impl MetalHeadlessRenderer {
    /// Draw into a caller-owned BGRA buffer, returning only when Metal has finished writing.
    ///
    /// # Safety
    /// The caller must have exclusive write access to the pixel buffer until this returns.
    pub unsafe fn render_to_pixel_buffer(
        &mut self,
        scene: &Scene,
        target: &objc2_core_video::CVPixelBuffer,
    ) -> Result<()> {
        use objc2_core_foundation::{CFDictionary, CFNumber};
        use objc2_core_video::{kCVMetalTextureUsage, kCVPixelFormatType_32BGRA};

        let width = CVPixelBufferGetWidth(target);
        let height = CVPixelBufferGetHeight(target);
        let viewport = size(
            DevicePixels(i32::try_from(width)?),
            DevicePixels(i32::try_from(height)?),
        );
        check_render_target_size(viewport)?;
        if CVPixelBufferGetPixelFormatType(target) != kCVPixelFormatType_32BGRA {
            anyhow::bail!("Metal export requires a BGRA pixel buffer");
        }

        let usage = CFNumber::new_i64(MTLTextureUsage::RenderTarget.0 as i64);
        // SAFETY: the CoreVideo key is an immutable framework constant.
        let attributes = CFDictionary::from_slices(&[unsafe { kCVMetalTextureUsage }], &[&*usage]);
        let mut raw = ptr::null_mut();
        // SAFETY: the dimensions and format match the single-plane target. The renderer
        // owns the cache and the output pointer is valid for the duration of the call.
        let status = unsafe {
            CVMetalTextureCache::create_texture_from_image(
                None,
                &self.renderer.core_video_texture_cache,
                target,
                Some(attributes.as_opaque()),
                MTLPixelFormat::BGRA8Unorm,
                width,
                height,
                0,
                ptr::NonNull::from(&mut raw),
            )
        };
        if status != kCVReturnSuccess {
            anyhow::bail!("Mapping the export buffer as a Metal render target failed ({status})");
        }
        let pointer = ptr::NonNull::new(raw).context("Missing CoreVideo render target")?;
        // SAFETY: the cache create call transfers one retained reference.
        let surface = unsafe { CFRetained::from_raw(pointer) };
        let texture = CVMetalTextureGetTexture(&surface).context("Missing Metal render target")?;
        let command = self.renderer.render_frame(scene, &texture, viewport)?;
        command.commit();
        command.waitUntilCompleted();
        if command.status() != objc2_metal::MTLCommandBufferStatus::Completed {
            anyhow::bail!("Metal export rendering failed: {:?}", command.error());
        }
        Ok(())
    }
}
