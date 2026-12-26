//! Explicit mapping between live editor state and its persisted subset.
//! Runtime resources and editing history are never serialized.

use crate::layout::MAX_TIMELINE_PIXELS_PER_SECOND;
use crate::layout::MIN_TIMELINE_PIXELS_PER_SECOND;
use crate::timeline::TimelineRuntimeState;
use ::timeline::{TimelineEditingState, TimelineSerialization};
use anyhow::{Result, ensure};
use gpui::{point, px};
use std::path::PathBuf;

impl TimelineRuntimeState {
    /// Loads an absolute timeline file path.
    pub(crate) fn load(path: PathBuf) -> Result<Self> {
        ensure!(path.is_absolute(), "Timeline path must be absolute");
        let document = TimelineSerialization::load(&path)?;
        Self::from_serialize(document, path)
    }

    pub(crate) fn save(&self) -> Result<()> {
        ensure!(self.path.is_absolute(), "Timeline path must be absolute");
        self.to_serialize().save(&self.path)
    }

    /// The editing state in the timeline file, if another program changed it. View preferences
    /// in the file are ignored. Returns `None` while a trim or text drag is in progress.
    pub(crate) fn external_edit(&self) -> Result<Option<TimelineEditingState>> {
        // 这两种拖动先改内存、松开时才保存，期间内存与文件不同并不代表文件被外部修改。
        if self.clip_trim_drag.is_some() || self.text_drag.is_some() {
            return Ok(None);
        }
        // 文件被外部删除时保留内存中的内容，下次保存会重新创建它。
        if !self.path.try_exists()? {
            return Ok(None);
        }
        let file_state = TimelineSerialization::load(&self.path)?.editing_state;
        // 比较序列化后的值：字幕背景的不透明度保存时会舍入，内存值与读回的值可能不同。
        if serde_json::to_value(&file_state)? == serde_json::to_value(&self.editing_state)? {
            return Ok(None);
        }
        Ok(Some(file_state))
    }

    /// Selects content, playhead, scroll offsets, zoom, and UI preferences.
    /// Excludes worker state, caches, tasks, history, and transient interactions.
    pub(crate) fn to_serialize(&self) -> TimelineSerialization {
        let mut document = TimelineSerialization::from_editing_state(&self.editing_state);
        document.set_view_state(
            self.playhead(),
            (
                -f32::from(self.h_scroll.offset().x),
                -f32::from(self.v_scroll.offset().y),
            ),
            self.pixels_per_second,
            self.snapping_enabled,
            self.track_magnet_enabled,
        );
        document
    }

    /// Rebuilds runtime resources and restores only persisted content/preferences.
    /// `path` must be absolute.
    pub(crate) fn from_serialize(document: TimelineSerialization, path: PathBuf) -> Result<Self> {
        ensure!(path.is_absolute(), "Timeline path must be absolute");
        let playhead = document.playhead();
        let (horizontal, vertical) = document.scroll_offset();
        let pixels_per_second = document.pixels_per_second();
        let snapping_enabled = document.snapping_enabled();
        let track_magnet_enabled = document.track_magnet_enabled();
        let mut runtime = Self::new(path, document.editing_state)?;
        runtime.set_playhead(playhead);
        runtime.h_scroll.set_offset(point(px(-horizontal), px(0.0)));
        runtime.v_scroll.set_offset(point(px(0.0), px(-vertical)));
        runtime.pixels_per_second = pixels_per_second.clamp(
            MIN_TIMELINE_PIXELS_PER_SECOND,
            MAX_TIMELINE_PIXELS_PER_SECOND,
        );
        runtime.snapping_enabled = snapping_enabled;
        runtime.track_magnet_enabled = track_magnet_enabled;
        Ok(runtime)
    }
}
