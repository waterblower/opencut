#![cfg(any(target_os = "macos", target_os = "ios"))]
//! OpenCut's adaptation of the GPUI Apple crate root. Compile the pinned sources
//! with one extra entry point inside the module that owns Metal render targets.

mod dispatcher {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/dispatcher.rs"));
}
pub mod display_link {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/display_link.rs"));
}
pub mod keychain {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/keychain.rs"));
}
mod metal_atlas {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/metal_atlas.rs"));
}
pub mod metal_renderer {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/metal_renderer.rs"));
    #[cfg(all(target_os = "macos", feature = "headless-renderer"))]
    include!("pixel_buffer.rs");
}
pub mod process_info {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/process_info.rs"));
}

#[cfg(feature = "font-kit")]
mod open_type {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/open_type.rs"));
}
#[cfg(feature = "font-kit")]
mod text_system {
    include!(concat!(env!("GPUI_APPLE_SRC"), "/text_system.rs"));
}

use objc2::MainThreadMarker;

pub use dispatcher::{AppleActivity, AppleDispatcher};
#[cfg(feature = "font-kit")]
pub use text_system::AppleTextSystem;

#[inline]
pub fn main_thread_marker() -> Option<MainThreadMarker> {
    thread_local! {
        static MAIN_THREAD_MARKER: Option<MainThreadMarker> = MainThreadMarker::new();
    }
    MAIN_THREAD_MARKER.with(|marker| *marker)
}
