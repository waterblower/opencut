use crate::clip_placement::ClipPlacementRejection;
use crate::editor::Editor;
use crate::event_bus::AppEvent;
use crate::layout::{
    MAX_TIMELINE_PIXELS_PER_SECOND, MIN_TIMELINE_PIXELS_PER_SECOND, RULER_HEIGHT, SNAP_DISTANCE_PX,
    TIMELINE_HEADER_HEIGHT, TIMELINE_PADDING, TRACK_HEADER_WIDTH, TRACK_HEIGHT, track_index_at_y,
};
use crate::preview::PreviewTarget;
use crate::timeline::{TimelineEditorExt, TimelineFrameIndex, TimelineRuntimeState};
use crate::timeline_clip::Clip;
use anyhow::Result;
use gpui::{
    Context, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollEvent, TouchPhase, Window, px,
};
use std::collections::HashSet;
use ulid::Ulid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TimelineTool {
    Selection,
    Blade,
}

#[derive(Clone)]
pub(super) struct ClipMoveItem {
    pub(super) clip_id: Ulid,
    original_timeline_start: TimelineFrameIndex,
    original_track_id: Ulid,
    original_track_index: usize,
}

pub(super) struct ClipMoveDrag {
    pub(super) anchor_clip_id: Ulid,
    start_x: f32,
    original_anchor_track_index: usize,
    pub(super) items: Vec<ClipMoveItem>,
    pub(super) placements: Vec<(Ulid, Ulid, TimelineFrameIndex)>,
    pub(super) invalid_reason: Option<&'static str>,
    pub(super) changed: bool,
}

#[derive(Clone)]
pub(super) struct MarqueeSelection {
    pub(super) start_x: f32,
    pub(super) start_y: f32,
    pub(super) current_x: f32,
    pub(super) current_y: f32,
    initial_selection: HashSet<Ulid>,
}

pub(super) struct TimelineInteractionState {
    pub(super) active_tool: TimelineTool,
    pub(super) selected_clip_id: Option<Ulid>,
    pub(super) selected_clip_ids: HashSet<Ulid>,
    pub(super) pointer_guide: Option<TimelineFrameIndex>,
    pub(super) snap_guide: Option<TimelineFrameIndex>,
    pub(super) clip_move_drag: Option<ClipMoveDrag>,
    pub(super) marquee_selection: Option<MarqueeSelection>,
}

// Public APIs only
impl TimelineInteractionState {
    /// Deselects clips that are not in `clips`. When the primary clip is gone, the first
    /// remaining selected clip becomes primary.
    pub(super) fn retain_selected_clips(&mut self, clips: &[Clip]) {
        let available_clip_ids = clips.iter().map(Clip::id).collect::<HashSet<_>>();
        self.selected_clip_ids
            .retain(|clip_id| available_clip_ids.contains(clip_id));
        self.selected_clip_id = self
            .selected_clip_id
            .filter(|clip_id| self.selected_clip_ids.contains(clip_id))
            .or_else(|| {
                clips
                    .iter()
                    .find(|clip| self.selected_clip_ids.contains(&clip.id()))
                    .map(Clip::id)
            });
    }
}

impl TimelineRuntimeState {
    pub(super) fn selected_clips_editable(&self) -> bool {
        !self.interaction.selected_clip_ids.is_empty()
            && self.interaction.selected_clip_ids.iter().all(|clip_id| {
                self.editing_state.clip(*clip_id).is_some()
                    && !self.editing_state.clip_locked(*clip_id)
            })
    }

    pub(super) fn selected_clip_ids_in_timeline_order(&self) -> Vec<Ulid> {
        self.editing_state
            .clips
            .iter()
            .filter(|clip| self.interaction.selected_clip_ids.contains(&clip.id()))
            .map(Clip::id)
            .collect()
    }

    pub(super) fn activate_timeline_tool(&mut self, tool: TimelineTool) {
        self.interaction.active_tool = tool;
        self.interaction.clip_move_drag = None;
        self.interaction.marquee_selection = None;
        self.interaction.snap_guide = None;
    }

    fn select_clips_in_marquee(&mut self) {
        let Some(selection) = self.interaction.marquee_selection.as_ref() else {
            return;
        };
        let left = selection.start_x.min(selection.current_x);
        let right = selection.start_x.max(selection.current_x);
        let top = selection.start_y.min(selection.current_y);
        let bottom = selection.start_y.max(selection.current_y);
        let scroll_x = f32::from(self.h_scroll.offset().x);
        let scroll_y = f32::from(self.v_scroll.offset().y);

        let mut selected = selection.initial_selection.clone();
        for (track_index, track) in self.editing_state.tracks.iter().enumerate() {
            let clip_top = TIMELINE_HEADER_HEIGHT
                + RULER_HEIGHT
                + track_index as f32 * TRACK_HEIGHT
                + scroll_y
                + 5.0;
            let clip_bottom = clip_top + TRACK_HEIGHT - 10.0;
            for clip in self.editing_state.clips_on_track(track.id) {
                let clip_left = TRACK_HEADER_WIDTH
                    + scroll_x
                    + TIMELINE_PADDING
                    + self.editing_state.seconds(clip.timeline_start()) as f32
                        * self.pixels_per_second;
                let clip_right = clip_left
                    + (self
                        .editing_state
                        .seconds(clip.frame_length(self.editing_state.settings.frame_rate))
                        as f32
                        * self.pixels_per_second);
                if clip_left <= right
                    && clip_right >= left
                    && clip_top <= bottom
                    && clip_bottom >= top
                {
                    selected.insert(clip.id());
                }
            }
        }
        self.interaction.selected_clip_id = self
            .editing_state
            .clips
            .iter()
            .find(|clip| selected.contains(&clip.id()))
            .map(Clip::id);
        self.interaction.selected_clip_ids = selected;
    }

    fn snap_time_ignoring(
        &self,
        time: TimelineFrameIndex,
        ignored_clip_ids: &HashSet<Ulid>,
    ) -> (TimelineFrameIndex, Option<TimelineFrameIndex>) {
        if !self.snapping_enabled {
            return (time.max(TimelineFrameIndex::ZERO), None);
        }
        let threshold = i64::from(
            self.editing_state
                .settings
                .frame_rate
                .ceil(SNAP_DISTANCE_PX as f64 / self.pixels_per_second as f64),
        )
        .max(1) as u64;
        let mut candidates = vec![TimelineFrameIndex::ZERO, self.playhead()];
        for clip in &self.editing_state.clips {
            if !ignored_clip_ids.contains(&clip.id()) {
                candidates.push(clip.timeline_start());
                candidates.push(clip.timeline_end(self.editing_state.settings.frame_rate));
            }
        }
        let snapped = candidates
            .into_iter()
            .filter(|candidate| candidate.abs_diff(time) <= threshold)
            .min_by_key(|candidate| candidate.abs_diff(time))
            .map(|candidate| (candidate.max(TimelineFrameIndex::ZERO), Some(candidate)));
        snapped.unwrap_or((time.max(TimelineFrameIndex::ZERO), None))
    }

    pub(super) fn snap_clip_start_ignoring(
        &self,
        start: TimelineFrameIndex,
        duration: TimelineFrameIndex,
        ignored_clip_ids: &HashSet<Ulid>,
    ) -> (TimelineFrameIndex, Option<TimelineFrameIndex>) {
        let (start_candidate, start_guide) = self.snap_time_ignoring(start, ignored_clip_ids);
        let (snapped_end, end_guide) = self.snap_time_ignoring(start + duration, ignored_clip_ids);
        let end_candidate = snapped_end - duration;
        choose_clip_snap(
            start,
            start_candidate,
            start_guide,
            end_candidate,
            end_guide,
        )
    }

    pub(super) fn zoom(&mut self, factor: f32, playhead_seconds: f64) {
        let previous_pixels_per_second = self.pixels_per_second;
        let pixels_per_second = (self.pixels_per_second * factor).clamp(
            MIN_TIMELINE_PIXELS_PER_SECOND,
            MAX_TIMELINE_PIXELS_PER_SECOND,
        );
        if pixels_per_second != previous_pixels_per_second {
            let mut scroll_offset = self.h_scroll.offset();
            scroll_offset.x = px(zoom_scroll_offset(
                f32::from(scroll_offset.x),
                playhead_seconds,
                previous_pixels_per_second,
                pixels_per_second,
            ));
            self.h_scroll.set_offset(scroll_offset);
            self.pixels_per_second = pixels_per_second;
        }
    }

    fn timeline_position_from_x(&self, x: f32) -> TimelineFrameIndex {
        let scroll_x: f32 = self.h_scroll.offset().x.into();
        let content_x = x - TRACK_HEADER_WIDTH - scroll_x - TIMELINE_PADDING;
        self.editing_state
            .nearest_time(content_x as f64 / self.pixels_per_second as f64)
            .max(TimelineFrameIndex::ZERO)
    }
}

fn choose_clip_snap(
    original_start: TimelineFrameIndex,
    start_candidate: TimelineFrameIndex,
    start_guide: Option<TimelineFrameIndex>,
    end_candidate: TimelineFrameIndex,
    end_guide: Option<TimelineFrameIndex>,
) -> (TimelineFrameIndex, Option<TimelineFrameIndex>) {
    match (start_guide, end_guide) {
        (None, None) => (original_start.max(TimelineFrameIndex::ZERO), None),
        (Some(guide), None) => (start_candidate.max(TimelineFrameIndex::ZERO), Some(guide)),
        (None, Some(guide)) => (end_candidate.max(TimelineFrameIndex::ZERO), Some(guide)),
        (Some(start_guide), Some(end_guide)) => {
            if end_candidate.abs_diff(original_start) < start_candidate.abs_diff(original_start) {
                (end_candidate.max(TimelineFrameIndex::ZERO), Some(end_guide))
            } else {
                (
                    start_candidate.max(TimelineFrameIndex::ZERO),
                    Some(start_guide),
                )
            }
        }
    }
}

fn zoom_scroll_offset(
    previous_offset: f32,
    anchor_seconds: f64,
    previous_pixels_per_second: f32,
    pixels_per_second: f32,
) -> f32 {
    let anchor_seconds = anchor_seconds as f32;
    (previous_offset + anchor_seconds * (previous_pixels_per_second - pixels_per_second)).min(0.0)
}

impl Editor {
    pub(super) fn update_pointer_guide(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_ref() else {
            return;
        };
        let position = timeline.timeline_position_from_x(event.position.x.into());
        let timeline = self.timeline.as_mut().expect("timeline was checked above");
        if timeline.interaction.pointer_guide != Some(position) {
            timeline.interaction.pointer_guide = Some(position);
            cx.notify();
        }
    }

    pub(super) fn update_pointer_guide_hover(
        &mut self,
        hovered: &bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !*hovered
            && self
                .timeline
                .as_mut()
                .is_some_and(|timeline| timeline.interaction.pointer_guide.take().is_some())
        {
            cx.notify();
        }
    }

    pub(super) fn handle_clip_mouse_down(
        &mut self,
        clip_id: Ulid,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(timeline) = self.timeline.as_ref() else {
            return Ok(());
        };
        let tool = timeline.interaction.active_tool;
        // 修饰键点击是切换多选、Blade 是切割，这两种情况按选中状态整体重建面板。
        let property_panel_event = match (tool, timeline.editing_state.clip(clip_id)) {
            (TimelineTool::Selection, Some(Clip::Text(_))) if !event.modifiers.secondary(cx) => {
                AppEvent::TextClipSelected { clip_id }
            }
            (TimelineTool::Selection, Some(Clip::Video(_))) if !event.modifiers.secondary(cx) => {
                AppEvent::VideoClipSelected { clip_id }
            }
            _ => AppEvent::RefreshPropertyPanel,
        };
        self.explorer.selected_file = None;
        self.emit_event(cx, property_panel_event); // 事件在本回调返回后处理，届时下面的选中已生效。
        match tool {
            TimelineTool::Selection => self.begin_clip_move(clip_id, event, cx)?,
            TimelineTool::Blade => {
                cx.stop_propagation();
                let Some(timeline) = self.timeline.as_mut() else {
                    return Ok(());
                };
                let Some(position) = timeline.interaction.pointer_guide else {
                    // do nothing: the pointer guide appears once the pointer moves over the timeline.
                    return Ok(());
                };
                timeline.blade_at(position)?;
            }
        }
        Ok(())
    }

    pub(super) fn begin_marquee_selection(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_ref() else {
            return;
        };
        if timeline.interaction.active_tool != TimelineTool::Selection {
            return;
        }
        if f32::from(event.position.x) < TRACK_HEADER_WIDTH {
            return;
        }
        let (x, y) = Self::timeline_pointer_position(
            event.position.x.into(),
            event.position.y.into(),
            self.timeline_height(window, cx),
            window,
        );
        let initial_selection = if event.modifiers.secondary(cx) {
            timeline.interaction.selected_clip_ids.clone()
        } else {
            HashSet::new()
        };
        self.timeline
            .as_mut()
            .expect("timeline was checked above")
            .interaction
            .marquee_selection = Some(MarqueeSelection {
            start_x: x,
            start_y: y,
            current_x: x,
            current_y: y,
            initial_selection,
        });
        if !event.modifiers.secondary(cx) {
            self.select_only_clip(None);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn update_marquee_selection(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let (x, y) = Self::timeline_pointer_position(
            event.position.x.into(),
            event.position.y.into(),
            self.timeline_height(window, cx),
            window,
        );
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let Some(selection) = timeline.interaction.marquee_selection.as_mut() else {
            return;
        };
        selection.current_x = x;
        selection.current_y = y;
        timeline.select_clips_in_marquee();
        cx.notify();
    }

    pub(super) fn finish_marquee_selection(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = Self::timeline_pointer_position(
            event.position.x.into(),
            event.position.y.into(),
            self.timeline_height(window, cx),
            window,
        );
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let Some(selection) = timeline.interaction.marquee_selection.as_mut() else {
            return;
        };
        selection.current_x = x;
        selection.current_y = y;
        timeline.select_clips_in_marquee();
        timeline.interaction.marquee_selection = None;
        cx.notify();
    }

    fn timeline_pointer_position(
        x: f32,
        y: f32,
        timeline_height: f32,
        window: &Window,
    ) -> (f32, f32) {
        let viewport = window.viewport_size();
        let viewport_width = f32::from(viewport.width);
        let viewport_height = f32::from(viewport.height);
        let timeline_top = (viewport_height - timeline_height).max(0.0); // 时间线面板贴底，顶部由分割后的高度推出。
        (
            x.clamp(TRACK_HEADER_WIDTH, viewport_width),
            (y - timeline_top).clamp(TIMELINE_HEADER_HEIGHT + RULER_HEIGHT, timeline_height),
        )
    }

    fn begin_clip_move(
        &mut self,
        clip_id: Ulid,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        cx.stop_propagation();
        if event.modifiers.secondary(cx) {
            self.toggle_clip_selection(clip_id);
            return Ok(());
        }
        if self
            .timeline
            .as_ref()
            .is_none_or(|timeline| !timeline.interaction.selected_clip_ids.contains(&clip_id))
        {
            self.select_only_clip(Some(clip_id));
        }
        let Some(timeline) = self.timeline.as_ref() else {
            return Ok(());
        };
        if !timeline.selected_clips_editable() {
            return Ok(());
        }
        let Some(anchor) = timeline.editing_state.clip(clip_id).cloned() else {
            return Ok(());
        };
        let Some(original_anchor_track_index) = timeline
            .editing_state
            .tracks
            .iter()
            .position(|track| track.id == anchor.track_id())
        else {
            return Ok(());
        };
        let items = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
            .filter_map(|clip| {
                let original_track_index = timeline
                    .editing_state
                    .tracks
                    .iter()
                    .position(|track| track.id == clip.track_id())?;
                Some(ClipMoveItem {
                    clip_id: clip.id(),
                    original_timeline_start: clip.timeline_start(),
                    original_track_id: clip.track_id(),
                    original_track_index,
                })
            })
            .collect::<Vec<_>>();
        if items.len()
            != self
                .timeline
                .as_ref()
                .expect("timeline was checked above")
                .interaction
                .selected_clip_ids
                .len()
        {
            return Ok(());
        }
        // 时间线预览播放的是编辑前的快照，拖动开始前先暂停它；
        // 文件预览与时间线无关，不暂停。
        if let PreviewTarget::Timeline { player, .. } = &self.preview.target {
            player.update(cx, |player, cx| {
                if player.backend().is_playing() {
                    player.toggle_playback(cx)
                } else {
                    Ok(())
                }
            })?;
        }
        let timeline = self.timeline.as_mut().expect("timeline was checked above");
        timeline.interaction.snap_guide = None;
        timeline.interaction.clip_move_drag = Some(ClipMoveDrag {
            anchor_clip_id: clip_id,
            start_x: f32::from(event.position.x) - f32::from(timeline.h_scroll.offset().x),
            original_anchor_track_index,
            placements: items
                .iter()
                .map(|item| {
                    (
                        item.clip_id,
                        item.original_track_id,
                        item.original_timeline_start,
                    )
                })
                .collect(),
            items,
            invalid_reason: None,
            changed: false,
        });
        Ok(())
    }

    pub(super) fn update_clip_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            return;
        }
        let Some(timeline) = self.timeline.as_ref() else {
            return;
        };
        let Some(drag) = timeline.interaction.clip_move_drag.as_ref() else {
            return;
        };
        let start_x = drag.start_x;
        let original_anchor_track_index = drag.original_anchor_track_index;
        let items = &drag.items;
        let raw_delta = timeline.editing_state.settings.frame_rate.delta(
            (f32::from(event.position.x) - f32::from(timeline.h_scroll.offset().x) - start_x)
                as f64
                / timeline.pixels_per_second as f64,
        );
        let earliest_start = items
            .iter()
            .map(|item| item.original_timeline_start)
            .min()
            .unwrap_or(TimelineFrameIndex::ZERO);
        let latest_end = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
            .map(|clip| clip.timeline_end(timeline.editing_state.settings.frame_rate))
            .max()
            .unwrap_or(earliest_start);
        // 吸附把被选中的 clips 当作一整段：用整段的起点和终点，而不是被抓住的那个 clip。
        let raw_selection_start = earliest_start
            + TimelineFrameIndex::from(i64::from(raw_delta).max(-i64::from(earliest_start)));
        // pointer 还没有横向移动时不 snap，单击只选中 clip。
        let (snapped_start, snap_guide) = if raw_delta == TimelineFrameIndex::ZERO {
            (raw_selection_start, None)
        } else {
            timeline.snap_clip_start_ignoring(
                raw_selection_start,
                latest_end - earliest_start,
                &timeline.interaction.selected_clip_ids,
            )
        };
        let timeline_delta = snapped_start - earliest_start;
        let viewport_height = f32::from(window.viewport_size().height);
        let track_top = viewport_height - self.timeline_height(window, cx)
            + TIMELINE_HEADER_HEIGHT
            + RULER_HEIGHT;
        let scroll_y: f32 = timeline.v_scroll.offset().y.into();
        let track_index = track_index_at_y(
            f32::from(event.position.y),
            track_top + scroll_y,
            TRACK_HEIGHT,
        );
        let requested_track_delta = usize::try_from(track_index)
            .ok()
            .map(|target| target as isize - original_anchor_track_index as isize)
            .unwrap_or(0);
        let first_track_index = items
            .iter()
            .map(|item| item.original_track_index)
            .min()
            .unwrap_or(0);
        let last_track_index = items
            .iter()
            .map(|item| item.original_track_index)
            .max()
            .unwrap_or(0);
        let maximum_track_index = timeline.editing_state.tracks.len().saturating_sub(1);
        let track_delta = requested_track_delta.clamp(
            -(first_track_index as isize),
            maximum_track_index.saturating_sub(last_track_index) as isize,
        );
        let placements_for_delta = |track_delta: isize| {
            items
                .iter()
                .filter_map(|item| {
                    let target_index = item.original_track_index.checked_add_signed(track_delta)?;
                    let track_id = timeline.editing_state.tracks.get(target_index)?.id;
                    Some((
                        item.clip_id,
                        track_id,
                        item.original_timeline_start + timeline_delta,
                    ))
                })
                .collect::<Vec<_>>()
        };
        let placements = placements_for_delta(track_delta);
        if placements == drag.placements && snap_guide == timeline.interaction.snap_guide {
            return;
        }
        let invalid_reason = if placements.len() != items.len() {
            Some("Destination track is unavailable")
        } else {
            timeline
                .editing_state
                .validate_clip_move_placements(&placements, &timeline.interaction.selected_clip_ids)
                .err()
                .map(|error| {
                    error
                        .downcast::<ClipPlacementRejection>()
                        .expect("clip move validation returns placement rejections")
                        .message()
                })
        };
        let moved_from_origin = timeline_delta != TimelineFrameIndex::ZERO || track_delta != 0;
        let timeline = self.timeline.as_mut().expect("timeline was checked above");
        if let Some(drag) = &mut timeline.interaction.clip_move_drag {
            drag.placements = placements;
            drag.invalid_reason = invalid_reason;
            drag.changed = moved_from_origin;
        }
        timeline.interaction.snap_guide = if invalid_reason.is_none() {
            snap_guide
        } else {
            None
        };
        cx.notify();
    }

    pub(super) fn toggle_snapping(&mut self) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        timeline.interaction.snap_guide = None;
        timeline.snapping_enabled = !timeline.snapping_enabled;
    }

    pub(super) fn finish_timeline_scroll(
        &mut self,
        event: &ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if event.delta.precise() {
            let delta = event.delta.pixel_delta(px(16.0));
            let horizontal = f32::from(delta.x);
            let vertical = f32::from(delta.y);
            let action = if horizontal.abs() < f32::EPSILON && vertical.abs() < f32::EPSILON {
                "idle"
            } else {
                "pan"
            };
            log::debug!(
                target: "opencut::timeline",
                "trackpad-scroll phase={:?} delta=({horizontal:.2}, {vertical:.2}) action={action}",
                event.touch_phase,
            );
        }
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        // Save each mouse-wheel step, or once a trackpad scroll gesture ends.
        let should_save_scroll =
            !event.delta.precise() || matches!(event.touch_phase, TouchPhase::Ended);
        if !should_save_scroll {
            return;
        }

        if let Err(error) = timeline.save() {
            log::error!("{error:?}");
        }
    }

    pub(super) fn ui_callback_seek_ruler(
        &mut self,
        position_x: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        self.focus_handle.focus(window, cx);
        let frame_index = timeline
            .timeline_position_from_x(position_x)
            .min(timeline.editing_state.content_duration());
        timeline.set_playhead(frame_index);
        if let Err(error) = timeline.save() {
            log::error!("{error:?}");
        }
        self.emit_event(cx, AppEvent::TimelineSeek { frame_index });
        cx.notify();
    }

    pub(super) fn step_playhead(&mut self, frames: i64) -> Result<()> {
        let Some(timeline) = self.timeline.as_mut() else {
            return Ok(());
        };
        if timeline.editing_state.clips.is_empty() {
            return Ok(());
        }
        let target = (timeline.playhead() + TimelineFrameIndex::from(frames)).clamp(
            TimelineFrameIndex::ZERO,
            timeline.editing_state.content_duration(),
        );
        if target != timeline.playhead()
            || !matches!(self.preview.target, PreviewTarget::Timeline { .. })
        {
            timeline.set_playhead(target);
            timeline.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/timeline_interactions.test.rs"]
mod tests;
