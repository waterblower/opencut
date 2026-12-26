use crate::editing::validate_clips_placements;
use crate::timeline::{TimelineEditorExt, TimelineRuntimeState, offline_asset_ids};
use ::timeline::{
    Asset, AudioClipProperties, Clip, FrameRate, TextBackground, TextClipProperties,
    TimelineEditingState, TimelineFrameIndex, Track, VideoClipProperties, compact_text_sections,
    remove_gaps,
};
use anyhow::{Result, anyhow, ensure};
use gpui::{Pixels, Point};
use std::collections::HashSet;
use std::path::PathBuf;
use ulid::Ulid;

pub(crate) const MIN_CLIP_GAIN_DB: f64 = -96.0;
pub(crate) const MAX_CLIP_GAIN_DB: f64 = 12.0;

#[derive(Clone, Debug)]
pub(crate) enum EditAction {
    TrimClip {
        timeline_path: PathBuf,
        pointer_x: f32,
        finished: bool,
    },
    AddClips {
        clips: Vec<Clip>,
        assets: Vec<Asset>,
    },
    AddClipsOnNewTrack {
        track: Track,
        clips: Vec<Clip>,
        assets: Vec<Asset>,
    },
    RemoveClips {
        clip_ids: HashSet<Ulid>,
        close_track_gaps: bool,
    },
    SplitClips {
        removed_clips: HashSet<Ulid>,
        added_clips: Vec<Clip>,
    },
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "only tests construct this variant")
    )]
    UpdateClip {
        clip: Clip,
    },
    MoveClips {
        placements: Vec<(Ulid, Ulid, TimelineFrameIndex)>,
    },
    SetVideoProperties {
        clip_ids: Vec<Ulid>,
        properties: VideoClipProperties,
    },
    SetVideoClipProperties {
        clip_ids: Vec<Ulid>,
        video_properties: VideoClipProperties,
        audio_properties: AudioClipProperties,
    },
    SetClipScale {
        clip_id: Ulid,
        scale: f64,
    },
    SetClipMuted {
        clip_id: Ulid,
        muted: bool,
    },
    SetClipGain {
        clip_id: Ulid,
        gain_db: f64,
    },
    SetTextContent {
        clip_id: Ulid,
        text: String,
    },
    SetTextFont {
        clip_id: Ulid,
        font: String,
    },
    SetTextFontSize {
        clip_id: Ulid,
        font_size: f64,
    },
    SetTextColor {
        clip_id: Ulid,
        color: u32, // 大端 ARGB，与 TextClipProperties::color 相同。
    },
    SetTextBackground {
        clip_id: Ulid,
        background: Option<TextBackground>,
    },
    SetTextBackgroundColor {
        clip_id: Ulid,
        red: u8,
        green: u8,
        blue: u8,
    },
    SetTextBackgroundAlpha {
        clip_id: Ulid,
        alpha: u8,
    },
    UpdateTextClipPosition {
        timeline_path: PathBuf,
        clip_id: Ulid,
        pointer: Point<Pixels>,
        finished: bool, // 松开时在同一事件内应用最终坐标并保存，避免提前清除拖动状态。
    },
    ApplyTextStyleToTrack {
        clip_id: Ulid,
        project_root: PathBuf,
    },
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "only tests construct this variant")
    )]
    SetTextProperties {
        clip_id: Ulid,
        properties: TextClipProperties,
    },
    AddTrack {
        track: Track,
    },
    DeleteTrack {
        track_id: Ulid,
    },
    MoveTrack {
        index: usize,
        target: usize,
    },
    ToggleTrackVisibility {
        track_id: Ulid,
    },
    ToggleTrackMute {
        track_id: Ulid,
    },
    ToggleTrackLock {
        track_id: Ulid,
    },
    SetFrameRate {
        frame_rate: FrameRate,
    },
    UpdateAssetPaths {
        paths: Vec<(Ulid, PathBuf)>,
    },
    ReplaceTimeline {
        timeline: TimelineEditingState,
    },
    KeepTextSections,
    RemoveGaps,
    Undo,
    Redo,
}

/// Applies an edit and returns whether the caller should save the timeline.
/// The preview player is not synced with it.
pub(crate) fn edit_timeline(
    timeline: &mut TimelineRuntimeState,
    action: EditAction,
) -> Result<bool> {
    struct Outcome {
        new_state: TimelineEditingState,
        record_history: bool,
        should_save: bool,
    }

    #[rustfmt::skip]
    let outcome =
        match action {
            EditAction::TrimClip {
                timeline_path,
                pointer_x,
                finished,
            } => {
                let mut data = timeline.editing_state.clone();
                if timeline.path != timeline_path {
                    return Ok(false);
                }
                let Some(drag) = timeline.clip_trim_drag.as_ref() else {
                    return Ok(false);
                };
                let original = &drag.original;
                let id = original.id();
                if data.clip_locked(id) {
                    if finished {
                        let save = drag.history_recorded;
                        timeline.clip_trim_drag = None;
                        timeline.interaction.snap_guide = None;
                        return Ok(save);
                    }
                    return Ok(false);
                }
                let frame_rate = data.settings.frame_rate;
                let start = original.timeline_start();
                let end = original.timeline_end(frame_rate);
                let original_edge = if drag.start_edge { start } else { end };
                let delta = frame_rate.delta(f64::from(
                    (pointer_x - f32::from(timeline.h_scroll.offset().x) - drag.pointer_x)
                        / timeline.pixels_per_second,
                ));
                let mut minimum = if drag.start_edge {
                    TimelineFrameIndex::ZERO
                } else {
                    start + TimelineFrameIndex::ONE_FRAME
                };
                let mut maximum = if drag.start_edge {
                    end - TimelineFrameIndex::ONE_FRAME
                } else {
                    TimelineFrameIndex::from(i64::MAX / 2)
                };
                for neighbor in data
                    .clips_on_track(original.track_id())
                    .filter(|clip| clip.id() != id)
                {
                    if drag.start_edge && neighbor.timeline_end(frame_rate) <= start {
                        minimum = minimum.max(neighbor.timeline_end(frame_rate));
                    } else if !drag.start_edge && neighbor.timeline_start() >= end {
                        maximum = maximum.min(neighbor.timeline_start());
                    }
                }
                let mut is_image = false;
                if let Some(asset_id) = original.asset_id() {
                    let asset = data
                        .asset(asset_id)
                        .ok_or_else(|| anyhow!("Source media not found"))?;
                    is_image = matches!(asset, timeline::Asset::Image(_));
                    if drag.start_edge && !is_image {
                        minimum = minimum.max(start - original.source_in().unwrap());
                    } else if !drag.start_edge && !is_image {
                        let source_limit = TimelineFrameIndex::from(
                            (asset.duration().unwrap_or(0.0) * frame_rate.frames_per_second()).floor() as i64,
                        );
                        maximum = maximum.min(
                            end + source_limit.max(original.source_out().unwrap())
                                - original.source_out().unwrap(),
                        );
                    }
                }
                if minimum > maximum {
                    return Ok(false);
                }
                let mut edge = (original_edge + delta).clamp(minimum, maximum);
                timeline.interaction.snap_guide = None;
                if timeline.snapping_enabled && delta != TimelineFrameIndex::ZERO {
                    let mut distance = crate::layout::SNAP_DISTANCE_PX as f64
                        / f64::from(timeline.pixels_per_second);
                    for target in
                        std::iter::once(TimelineFrameIndex::ZERO)
                            .chain(std::iter::once(timeline.playhead()))
                            .chain(data.clips.iter().filter(|clip| clip.id() != id).flat_map(
                                |clip| [clip.timeline_start(), clip.timeline_end(frame_rate)],
                            ))
                    {
                        if target < minimum || target > maximum {
                            continue;
                        }
                        let candidate_distance = (frame_rate.seconds(target)
                            - frame_rate.seconds(original_edge + delta))
                        .abs();
                        if candidate_distance < distance {
                            distance = candidate_distance;
                            edge = target;
                            timeline.interaction.snap_guide = Some(target);
                        }
                    }
                }
                let mut updated = original.clone();
                match &mut updated {
                    Clip::Text(text) => {
                        if drag.start_edge {
                            text.timeline_start = edge;
                            text.duration = frame_rate.duration(end - edge);
                        } else {
                            text.duration = frame_rate.duration(edge - start);
                        }
                    }
                    Clip::Video(media) => {
                        if drag.start_edge {
                            media.timeline_start = edge;
                            if is_image {
                                media.source_out -= edge - start;
                            } else {
                                media.source_in += edge - start;
                            }
                        } else {
                            media.source_out += edge - end;
                        }
                    }
                    Clip::Audio(media) => {
                        if drag.start_edge {
                            media.timeline_start = edge;
                            media.source_in += edge - start;
                        } else {
                            media.source_out += edge - end;
                        }
                    }
                }
                let index = data
                    .clip_index(id)
                    .ok_or_else(|| anyhow!("Clip {id} not found"))?;
                let current = &data.clips[index];
                let changed = current.timeline_start() != updated.timeline_start()
                    || current.frame_length(frame_rate) != updated.frame_length(frame_rate);
                if changed {
                    data.clips.remove(index);
                    validate_clips_placements(&data, std::slice::from_ref(&updated))?;
                    data.clips.insert(index, updated);
                    data.validate()?;
                    if !drag.history_recorded {
                        timeline.record_editing_history();
                        timeline.clip_trim_drag.as_mut().unwrap().history_recorded = true;
                    }
                    timeline.editing_state = data;
                }
                if finished {
                    let completed = timeline.clip_trim_drag.take().unwrap();
                    timeline.interaction.snap_guide = None;
                    timeline.set_playhead(timeline.playhead());
                    return Ok(completed.history_recorded);
                }
                return Ok(false);
            }
            EditAction::UpdateTextClipPosition {
                timeline_path,
                clip_id,
                pointer,
                finished,
            } => {
                let Some(drag) = timeline.text_drag.as_ref() else {
                    return Ok(false);
                };
                if drag.timeline_path != timeline_path
                    || drag.clip_id != clip_id
                    || timeline.path != timeline_path
                {
                    return Ok(false);
                }
                let Some(Clip::Text(clip)) = timeline.editing_state.clip(clip_id) else {
                    return Ok(false);
                };
                if !timeline
                    .editing_state
                    .tracks
                    .iter()
                    .any(|track| track.id == clip.track_id && !track.locked)
                {
                    return Ok(false);
                }
                let mut position_x = (drag.original.x
                    + f64::from(
                        f32::from(pointer.x - drag.start.x) / f32::from(drag.canvas_size.width),
                    ))
                .clamp(0.0, 1.0);
                let mut position_y = (drag.original.y
                    + f64::from(
                        f32::from(pointer.y - drag.start.y) / f32::from(drag.canvas_size.height),
                    ))
                .clamp(0.0, 1.0);
                if timeline.snapping_enabled {
                    for (position, canvas_extent, text_extent) in [
                        (
                            &mut position_x,
                            drag.canvas_size.width,
                            drag.text_size.width,
                        ),
                        (
                            &mut position_y,
                            drag.canvas_size.height,
                            drag.text_size.height,
                        ),
                    ] {
                        let extent = f64::from(f32::from(canvas_extent));
                        let half_text = f64::from(f32::from(text_extent)) / (2.0 * extent);
                        let mut nearest_distance = 8.0 / extent; // 屏幕逻辑像素阈值，不随画布缩放变化。
                        let unsnapped = *position;
                        for target in [0.5, half_text, 1.0 - half_text] {
                            if !(0.0..=1.0).contains(&target) {
                                continue;
                            }
                            let distance = (unsnapped - target).abs();
                            if distance < nearest_distance {
                                nearest_distance = distance;
                                *position = target;
                            }
                        }
                    }
                }
                if (clip.properties.position.x, clip.properties.position.y)
                    != (position_x, position_y)
                {
                    if !drag.history_recorded {
                        timeline.record_editing_history();
                        timeline.text_drag.as_mut().unwrap().history_recorded = true;
                    }
                    if let Some(Clip::Text(clip)) = timeline.editing_state.clip_mut(clip_id) {
                        clip.properties.position.x = position_x;
                        clip.properties.position.y = position_y;
                    }
                }
                if finished {
                    let finished_drag = timeline.text_drag.take().unwrap();
                    return Ok(finished_drag.history_recorded);
                }
                return Ok(false);
            }
            EditAction::ApplyTextStyleToTrack {
                clip_id,
                project_root,
            } => {
                let Some(Clip::Text(_)) = timeline.editing_state.clip(clip_id) else {
                    let relative_path = timeline.path.strip_prefix(&project_root)?;
                    return Err(anyhow!(
                        "Source text clip {clip_id} not found in timeline {}",
                        relative_path.display()
                    ));
                };
                let new_state = timeline
                    .editing_state
                    .edit(EditAction::ApplyTextStyleToTrack {
                        clip_id,
                        project_root,
                    })?;
                Outcome {
                    new_state,
                    record_history: true,
                    should_save: true,
                }
            }
            action @ EditAction::ReplaceTimeline { .. } => {
                let new_state = timeline.editing_state.edit(action)?;
                Outcome {
                    new_state,
                    record_history: false, // 撤销/重做由调用方维护历史栈。
                    should_save: true,
                }
            }
            EditAction::Undo => {
                let Some(snapshot) = timeline.undo_stack.last().cloned() else {
                    return Ok(false);
                };
                let current = timeline.editing_state.clone();
                let new_state = timeline
                    .editing_state
                    .edit(EditAction::ReplaceTimeline { timeline: snapshot })?;
                // 后处理：移动历史栈，并从选择中去掉撤销后已不存在的片段。
                timeline.undo_stack.pop();
                timeline.redo_stack.push(current);
                let available_clip_ids = new_state.clips.iter().map(Clip::id).collect::<HashSet<_>>();
                timeline
                    .interaction
                    .selected_clip_ids
                    .retain(|clip_id| available_clip_ids.contains(clip_id));
                timeline.interaction.selected_clip_id = timeline
                    .interaction
                    .selected_clip_id
                    .filter(|clip_id| timeline.interaction.selected_clip_ids.contains(clip_id))
                    .or_else(|| {
                        new_state
                            .clips
                            .iter()
                            .find(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
                            .map(Clip::id)
                    });
                Outcome {
                    new_state,
                    record_history: false, // 历史栈已在上面移动，不再记录。
                    should_save: true,
                }
            }
            EditAction::Redo => {
                let Some(snapshot) = timeline.redo_stack.last().cloned() else {
                    return Ok(false);
                };
                let current = timeline.editing_state.clone();
                let new_state = timeline
                    .editing_state
                    .edit(EditAction::ReplaceTimeline { timeline: snapshot })?;
                // 后处理：移动历史栈，并从选择中去掉重做后已不存在的片段。
                timeline.redo_stack.pop();
                timeline.undo_stack.push(current);
                let available_clip_ids = new_state.clips.iter().map(Clip::id).collect::<HashSet<_>>();
                timeline
                    .interaction
                    .selected_clip_ids
                    .retain(|clip_id| available_clip_ids.contains(clip_id));
                timeline.interaction.selected_clip_id = timeline
                    .interaction
                    .selected_clip_id
                    .filter(|clip_id| timeline.interaction.selected_clip_ids.contains(clip_id))
                    .or_else(|| {
                        new_state
                            .clips
                            .iter()
                            .find(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
                            .map(Clip::id)
                    });
                Outcome {
                    new_state,
                    record_history: false, // 历史栈已在上面移动，不再记录。
                    should_save: true,
                }
            }
            action @ (EditAction::RemoveClips { .. }
            | EditAction::DeleteTrack { .. }
            | EditAction::KeepTextSections) => {
                let new_state = timeline.editing_state.edit(action)?;
                // 后处理：片段可能已删除或裁剪，清空选择。
                timeline.interaction.selected_clip_ids.clear();
                timeline.interaction.selected_clip_id = None;
                Outcome {
                    new_state,
                    record_history: true,
                    should_save: true,
                }
            }
            EditAction::SetFrameRate { frame_rate } => {
                let previous = timeline.editing_state.settings.frame_rate;
                let new_state = timeline
                    .editing_state
                    .edit(EditAction::SetFrameRate { frame_rate })?;
                let new_playhead = match new_state.clips.is_empty() {
                    true => timeline.playhead(),
                    false => previous.rescale_nearest(timeline.playhead(), frame_rate),
                };
                timeline.record_editing_history();
                timeline.editing_state = new_state;
                timeline.set_playhead(new_playhead); // 在新 editing state 生效后设置，按新长度 clamp。
                return Ok(true);
            }
            action => {
                // 其余编辑不需要前处理与后处理：只修改 editing state，记录历史并保存。
                let new_state = timeline.editing_state.edit(action)?;
                Outcome {
                    new_state,
                    record_history: true,
                    should_save: true,
                }
            }
        };

    let new_offline_asset_ids = offline_asset_ids(&timeline.path, &outcome.new_state)?;
    if outcome.record_history {
        timeline.record_editing_history();
    }
    timeline.offline_asset_ids = new_offline_asset_ids;
    timeline.editing_state = outcome.new_state;
    timeline.set_playhead(timeline.playhead());
    Ok(outcome.should_save)
}

trait TimelineEditExt {
    /// Returns an edited copy of the editing state.
    fn edit(&self, action: EditAction) -> Result<TimelineEditingState>;
}

impl TimelineEditExt for TimelineEditingState {
    fn edit(&self, action: EditAction) -> Result<TimelineEditingState> {
        let mut data = self.clone();
        match action {
            EditAction::TrimClip { .. } | EditAction::UpdateTextClipPosition { .. } => {
                // do nothing: 拖动依赖视图状态，由 edit_timeline 处理。
            }
            EditAction::Undo | EditAction::Redo => {
                // do nothing: 历史栈属于 TimelineRuntimeState，由 edit_timeline 处理。
            }
            EditAction::KeepTextSections => {
                data = compact_text_sections(self)?;
            }
            EditAction::RemoveGaps => {
                data = remove_gaps(self);
            }
            EditAction::AddClips { clips, assets } => {
                data.assets.extend(assets);
                validate_clips_placements(&data, &clips)?;
                data.clips.extend(clips);
            }
            EditAction::AddClipsOnNewTrack {
                track,
                clips,
                assets,
            } => {
                data.tracks.push(track);
                data.assets.extend(assets);
                validate_clips_placements(&data, &clips)?;
                data.clips.extend(clips);
            }
            EditAction::RemoveClips {
                clip_ids,
                close_track_gaps,
            } => {
                if close_track_gaps {
                    let frame_rate = data.settings.frame_rate;
                    ripple_clips_after_deletion(&mut data.clips, &clip_ids, frame_rate);
                }
                data.clips.retain(|clip| !clip_ids.contains(&clip.id()));
            }
            EditAction::SplitClips {
                removed_clips,
                added_clips,
            } => {
                data.clips
                    .retain(|clip| !removed_clips.contains(&clip.id()));
                validate_clips_placements(&data, &added_clips)?;
                data.clips.extend(added_clips);
            }
            EditAction::MoveClips { placements } => {
                let ids = placements.iter().map(|(id, _, _)| *id).collect();
                data.validate_clip_move_placements(&placements, &ids)?;
                for (id, track_id, start) in placements {
                    if let Some(clip) = data.clip_mut(id) {
                        clip.set_timeline_start(start);
                        clip.set_track_id(track_id);
                    }
                }
            }
            EditAction::UpdateClip { clip } => {
                let index = data
                    .clip_index(clip.id())
                    .ok_or_else(|| anyhow!("The clip being updated no longer exists"))?;
                if let (Clip::Text(previous), Clip::Text(updated)) = (&data.clips[index], &clip)
                    && previous.track_id == updated.track_id
                    && previous.timeline_start == updated.timeline_start
                    && previous.duration == updated.duration
                {
                    data.clips[index] = clip;
                } else {
                    data.clips.remove(index);
                    validate_clips_placements(&data, std::slice::from_ref(&clip))?;
                    data.clips.insert(index, clip);
                }
            }
            EditAction::SetVideoProperties {
                clip_ids,
                properties,
            } => {
                for clip in &mut data.clips {
                    if clip_ids.contains(&clip.id())
                        && let Some(media) = clip.video_mut()
                    {
                        media.video_properties = properties;
                    }
                }
            }
            EditAction::SetVideoClipProperties {
                clip_ids,
                video_properties,
                audio_properties,
            } => {
                for clip in &mut data.clips {
                    if clip_ids.contains(&clip.id())
                        && let Clip::Video(media) = clip
                    {
                        media.video_properties = video_properties;
                        media.audio_properties = audio_properties;
                    }
                }
            }
            EditAction::SetClipScale { clip_id, scale } => {
                if !scale.is_finite() || !(0.0..=100.0).contains(&scale) {
                    return Err(anyhow!("Clip scale must be between 0 and 100"));
                }
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Clip {clip_id} is on a locked track"));
                }
                let Some(Clip::Video(clip)) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Video clip {clip_id} was not found"));
                };
                clip.video_properties.scale = scale;
            }
            EditAction::SetClipMuted { clip_id, muted } => {
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let audio_properties = match clip {
                    Clip::Video(clip) => &mut clip.audio_properties,
                    Clip::Audio(clip) => &mut clip.audio_properties,
                    Clip::Text(_) => return Err(anyhow!("Clip {clip_id} is a text clip")),
                };
                audio_properties.muted = muted;
            }
            EditAction::SetClipGain { clip_id, gain_db } => {
                if !(MIN_CLIP_GAIN_DB..=MAX_CLIP_GAIN_DB).contains(&gain_db) {
                    return Err(anyhow!(
                        "Gain {gain_db} dB is outside {MIN_CLIP_GAIN_DB}..{MAX_CLIP_GAIN_DB} dB"
                    ));
                }
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let audio_properties = match clip {
                    Clip::Video(clip) => &mut clip.audio_properties,
                    Clip::Audio(clip) => &mut clip.audio_properties,
                    Clip::Text(_) => return Err(anyhow!("Clip {clip_id} is a text clip")),
                };
                audio_properties.gain_db = gain_db;
            }
            EditAction::SetTextContent { clip_id, text } => {
                ensure!(
                    !data.clip_locked(clip_id),
                    "Text clip {clip_id} is on a locked track"
                );
                if let Some(Clip::Text(clip)) = data.clip_mut(clip_id) {
                    clip.properties.text = text;
                }
            }
            EditAction::SetTextFont { clip_id, font } => {
                if font.trim().is_empty() {
                    return Err(anyhow!("Font family must not be empty"));
                }
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let Clip::Text(text_clip) = clip else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                text_clip.properties.font = font;
            }
            EditAction::SetTextFontSize { clip_id, font_size } => {
                if !font_size.is_finite() || font_size <= 0.0 {
                    return Err(anyhow!("Font size must be a positive finite number"));
                }
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let Clip::Text(text_clip) = clip else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                text_clip.properties.font_size = font_size;
            }
            EditAction::SetTextColor { clip_id, color } => {
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let Clip::Text(text_clip) = clip else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                text_clip.properties.color = color;
            }
            EditAction::SetTextBackground {
                clip_id,
                background,
            } => {
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(clip) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} was not found"));
                };
                let Clip::Text(text_clip) = clip else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                text_clip.properties.background = background;
            }
            EditAction::SetTextBackgroundColor {
                clip_id,
                red,
                green,
                blue,
            } => {
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(Clip::Text(text_clip)) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                let Some(background) = text_clip.properties.background.as_mut() else {
                    return Err(anyhow!("Text clip {clip_id} has no background"));
                };
                background.red = red;
                background.green = green;
                background.blue = blue;
            }
            EditAction::SetTextBackgroundAlpha { clip_id, alpha } => {
                if data.clip_locked(clip_id) {
                    return Err(anyhow!("Text clip {clip_id} is on a locked track"));
                }
                let Some(Clip::Text(text_clip)) = data.clip_mut(clip_id) else {
                    return Err(anyhow!("Clip {clip_id} is not a text clip"));
                };
                let Some(background) = text_clip.properties.background.as_mut() else {
                    return Err(anyhow!("Text clip {clip_id} has no background"));
                };
                background.alpha = alpha;
            }
            EditAction::ApplyTextStyleToTrack { clip_id, .. } => {
                let Some(Clip::Text(source)) = data.clip(clip_id) else {
                    // do nothing: edit_timeline 已检查源文本片段存在。
                    return Ok(data);
                };
                let track_id = source.track_id;
                let properties = source.properties.clone();
                for clip in &mut data.clips {
                    let Clip::Text(target) = clip else {
                        continue;
                    };
                    if target.track_id != track_id || target.id() == clip_id {
                        continue;
                    }
                    let mut updated = properties.clone();
                    updated.text = target.properties.text.clone();
                    if target.properties != updated {
                        target.properties = updated;
                    }
                }
            }
            EditAction::SetTextProperties {
                clip_id,
                properties,
            } => {
                if let Some(Clip::Text(clip)) = data.clip_mut(clip_id) {
                    clip.properties = properties;
                }
            }
            EditAction::AddTrack { track } => data.tracks.push(track),
            EditAction::DeleteTrack { track_id } => {
                data.tracks.retain(|track| track.id != track_id);
                data.clips.retain(|clip| clip.track_id() != track_id);
            }
            EditAction::MoveTrack { index, target } => {
                ensure!(
                    index < data.tracks.len() && target < data.tracks.len(),
                    "The track being moved or its destination no longer exists"
                );
                data.tracks.swap(index, target);
            }
            EditAction::ToggleTrackVisibility { track_id } => {
                if let Some(track) = data.track_mut(track_id) {
                    track.visible = !track.visible;
                }
            }
            EditAction::ToggleTrackMute { track_id } => {
                if let Some(track) = data.track_mut(track_id) {
                    track.muted = !track.muted;
                }
            }
            EditAction::ToggleTrackLock { track_id } => {
                if let Some(track) = data.track_mut(track_id) {
                    track.locked = !track.locked;
                }
            }
            EditAction::SetFrameRate { frame_rate } => data.set_frame_rate(frame_rate),
            EditAction::UpdateAssetPaths { paths } => {
                for (asset_id, path) in paths {
                    if let Some(asset) = data.assets.iter_mut().find(|asset| asset.id() == asset_id)
                    {
                        asset.set_path(path);
                    }
                }
            }
            EditAction::ReplaceTimeline { timeline: updated } => {
                data = updated;
            }
        }

        data.validate()?;
        Ok(data)
    }
}

fn ripple_clips_after_deletion(
    clips: &mut [Clip],
    deleted_ids: &HashSet<Ulid>,
    frame_rate: FrameRate,
) {
    if deleted_ids.len() != 1 {
        return;
    }

    let deleted = clips
        .iter()
        .filter(|clip| deleted_ids.contains(&clip.id()))
        .map(|clip| {
            (
                clip.track_id(),
                clip.timeline_end(frame_rate),
                clip.frame_length(frame_rate),
            )
        })
        .collect::<Vec<_>>();

    for clip in clips
        .iter_mut()
        .filter(|clip| !deleted_ids.contains(&clip.id()))
    {
        let shift = deleted
            .iter()
            .filter(|(track_id, deleted_end, _)| {
                *track_id == clip.track_id() && *deleted_end <= clip.timeline_start()
            })
            .fold(TimelineFrameIndex::ZERO, |total, (_, _, duration)| {
                total + *duration
            });
        clip.set_timeline_start(clip.timeline_start() - shift);
    }
}

#[cfg(test)]
#[path = "tests/editing_state.test.rs"]
mod tests;
