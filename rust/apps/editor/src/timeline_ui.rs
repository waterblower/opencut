use crate::asset::IconName;
use crate::context_menu::ContextMenu;
use crate::edit_action::EditAction;
use crate::editor::Editor;
use crate::event_bus::{AppEvent, AssetDragMoveEvent};
use crate::explorer_drag::AssetBeingDragged;
use crate::explorer_file_entry::FileTreeEntry;
use crate::layout::{
    RULER_HEIGHT, TIMELINE_HEADER_HEIGHT, TIMELINE_PADDING, TRACK_HEADER_WIDTH, TRACK_HEIGHT,
};
use crate::preview::PreviewTarget;
use crate::theme::{ACCENT, BORDER, ERROR, MUTED, SURFACE, SURFACE_HOVER, TEXT};
use crate::time_format::format_time;
use crate::timeline::{DropPreview, TimelineFrameIndex};
use crate::timeline_interactions::{MarqueeSelection, TimelineTool};
use crate::track::TrackKind;
use crate::track_ui::preview_drop_asset;
use gpui::prelude::*;
use gpui::{
    CursorStyle, DragMoveEvent, Empty, MouseButton, MouseDownEvent, MouseUpEvent, Window, div, px,
    rgb, rgba, svg,
};
use std::collections::HashMap;

// 捏合增量倍率；越大缩放越灵敏。It's fun to be PI.
const TIMELINE_PINCH_SENSITIVITY: f32 = std::f32::consts::PI;

struct RulerDrag;

const MAX_RULER_TICKS: usize = 240;
const MIN_RULER_LABEL_SPACING: f32 = 72.0;
const MIN_FRAME_TICK_SPACING: f32 = 4.0;
const FRAME_TICK_OVERSCAN: f32 = 120.0;
const TICK_STEPS: [f64; 12] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
];

fn timeline_marquee(selection: &MarqueeSelection) -> gpui::AnyElement {
    let left = selection.start_x.min(selection.current_x);
    let top = selection.start_y.min(selection.current_y);
    let width = (selection.start_x - selection.current_x).abs();
    let height = (selection.start_y - selection.current_y).abs();

    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .border_1()
        .border_color(rgb(ACCENT))
        .bg(gpui::rgba(0xf0b75e24))
        .into_any_element()
}

impl Editor {
    pub(super) fn timeline_view(
        &self,
        editor_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(timeline) = self.timeline.as_ref() else {
            return div()
                .id("editor-timeline-empty")
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(0x0a0a0c))
                .text_color(rgb(MUTED))
                .child("Create or select a timeline to begin editing")
                .into_any_element();
        };
        let frames_per_second = timeline
            .editing_state
            .settings
            .frame_rate
            .frames_per_second();

        div()
            .id("editor-timeline")
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0a0a0c))
            .on_mouse_move(cx.listener(Self::update_clip_move))
            .on_mouse_move(cx.listener(Self::update_marquee_selection))
            .on_scroll(cx.listener(Self::finish_timeline_scroll))
            .on_pinch(cx.listener(pinch_timeline))
            .on_mouse_up(MouseButton::Left, cx.listener(finish_clip_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(Self::finish_marquee_selection),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish_clip_move))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(Self::finish_marquee_selection),
            )
            .child(self.timeline_toolbar(frames_per_second, cx))
            .child(self.timeline_tracks_container(editor_width, cx))
            .when_some(
                timeline.interaction.marquee_selection.as_ref(),
                |this, selection| this.child(timeline_marquee(selection)),
            )
            .into_any_element()
    }

    fn timeline_tracks_container(
        &self,
        editor_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let timeline = self
            .timeline
            .as_ref()
            .expect("timeline view requires timeline state");
        let mut displayed_end = timeline.editing_state.content_duration();
        if let Some(drag) = &timeline.interaction.clip_move_drag {
            let starts = drag
                .placements
                .iter()
                .map(|(clip_id, _, start)| (*clip_id, *start))
                .collect::<HashMap<_, _>>();
            for clip in &timeline.editing_state.clips {
                let Some(start) = starts.get(&clip.id()) else {
                    continue;
                };
                displayed_end = displayed_end
                    .max(*start + clip.frame_length(timeline.editing_state.settings.frame_rate));
            }
        }
        let viewport_width = (editor_width - TRACK_HEADER_WIDTH).max(0.0);
        let content_end = TIMELINE_PADDING
            + timeline.editing_state.seconds(displayed_end) as f32 * timeline.pixels_per_second;
        // 末尾预留半个可视区域，使内容结尾或拖动片段的结尾能滚动到标尺中点。
        let timeline_width = (content_end + viewport_width * 0.5).max(viewport_width);
        let max_scroll = ((timeline_width - viewport_width) * 100.0).round() / 100.0;
        // 滚轮偏移在 GPUI 绘制前才会限界；标尺构建时先限界，避免读到临时越界值而抖动。
        let scroll_offset_x = f32::from(timeline.h_scroll.offset().x).clamp(-max_scroll, 0.0);
        let duration =
            ((timeline_width - TIMELINE_PADDING).max(0.0) / timeline.pixels_per_second) as f64;
        let track_headers = timeline
            .editing_state
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| self.track_header(index, track, cx))
            .collect::<Vec<_>>();
        let track_rows = timeline
            .editing_state
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| self.track_row(index, track, timeline_width, cx))
            .collect::<Vec<_>>();
        let new_track_drop_preview =
            match &timeline.preview_drop_asset {
                Some(drop_preview @ DropPreview::NewTrack { .. }) => {
                    Some(div().relative().w_full().h(px(TRACK_HEIGHT)).children(
                        preview_drop_asset(
                            drop_preview,
                            &timeline.editing_state,
                            timeline.pixels_per_second,
                        ),
                    ))
                }
                Some(DropPreview::ExistingTrack(_)) | None => None,
            };
        let tracks = div()
            .id("timeline-tracks-vertical-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&timeline.v_scroll)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                    editor.begin_marquee_selection(event, window, cx);
                }),
            )
            .child(
                div()
                    .h(px(RULER_HEIGHT
                        + timeline.editing_state.tracks.len() as f32
                            * TRACK_HEIGHT))
                    .min_h_full()
                    .w_full()
                    .flex()
                    .child(
                        div()
                            .w(px(TRACK_HEADER_WIDTH))
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .h(px(RULER_HEIGHT))
                                    .flex_shrink_0()
                                    .border_b_1()
                                    .border_color(rgb(BORDER)),
                            )
                            .children(track_headers),
                    )
                    .child(
                        div()
                            .id("editor-timeline-scroll")
                            .min_w_0()
                            .flex_1()
                            .h_full()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&timeline.h_scroll)
                            .cursor(match timeline.interaction.active_tool {
                                TimelineTool::Blade => CursorStyle::Crosshair,
                                TimelineTool::Selection => CursorStyle::Arrow,
                            })
                            .on_mouse_move(cx.listener(Self::update_pointer_guide))
                            .on_hover(cx.listener(Self::update_pointer_guide_hover))
                            .child(
                                div()
                                    .relative()
                                    .w(px(timeline_width))
                                    .min_h_full()
                                    .on_drag_move::<FileTreeEntry>(cx.listener(
                                        move |editor,
                                              event: &DragMoveEvent<FileTreeEntry>,
                                              _,
                                              cx| {
                                            let event = AssetDragMoveEvent {
                                                event: event.event.clone(),
                                                bounds: event.bounds,
                                            };
                                            editor.emit_event(cx, AppEvent::DragMove(event));
                                        },
                                    ))
                                    .on_drop(cx.listener(
                                        move |editor, _drag: &FileTreeEntry, _, cx| {
                                            editor.emit_event(cx, AppEvent::DragDrop);
                                        },
                                    ))
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        cx.listener(|editor, _, _, cx| {
                                            if !cx.has_active_drag() {
                                                return;
                                            }
                                            editor.active_asset_drag = AssetBeingDragged::None;
                                            if let Some(timeline) = editor.timeline.as_mut() {
                                                timeline.preview_drop_asset = None;
                                                timeline.interaction.snap_guide = None;
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child(div().h(px(RULER_HEIGHT)).flex_shrink_0())
                                    .children(track_rows)
                                    .children(new_track_drop_preview)
                                    .child(self.timeline_playhead(cx))
                                    .when_some(timeline.interaction.snap_guide, |this, guide| {
                                        let guide_left = TIMELINE_PADDING
                                            + timeline.editing_state.seconds(guide) as f32
                                                * timeline.pixels_per_second;
                                        this.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left(px(guide_left))
                                                .w(px(2.0))
                                                .bg(rgb(0x63c8ff))
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .top_0()
                                                        .left(px(-3.0))
                                                        .size_2()
                                                        .rounded_full()
                                                        .bg(rgb(0x63c8ff)),
                                                ),
                                        )
                                    })
                                    .when_some(
                                        timeline.interaction.pointer_guide,
                                        |this, position| {
                                            let guide_left = TIMELINE_PADDING
                                                + timeline.editing_state.seconds(position) as f32
                                                    * timeline.pixels_per_second;
                                            this.child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left(px(guide_left))
                                                    .w(px(2.0))
                                                    .bg(rgb(ERROR))
                                                    .when(
                                                        timeline.interaction.active_tool
                                                            == TimelineTool::Blade,
                                                        |this| this.cursor(CursorStyle::Crosshair),
                                                    ),
                                            )
                                        },
                                    )
                                    .when_some(
                                        match &self.context_menu {
                                            ContextMenu::TextTrack(menu) => Some(menu.position),
                                            ContextMenu::None
                                            | ContextMenu::File(_)
                                            | ContextMenu::TimelineClip(_) => None,
                                        },
                                        |this, position| {
                                            let guide_left = TIMELINE_PADDING
                                                + timeline.editing_state.seconds(position) as f32
                                                    * timeline.pixels_per_second;
                                            this.child(
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left(px(guide_left))
                                                    .w_0()
                                                    .border_l_1()
                                                    .border_dashed()
                                                    .border_color(rgb(ACCENT)),
                                            )
                                        },
                                    ),
                            ),
                    ),
            )
            .into_any_element();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(tracks)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(RULER_HEIGHT))
                    .flex()
                    .occlude()
                    .bg(rgb(0x0a0a0c))
                    .child(
                        div()
                            .w(px(TRACK_HEADER_WIDTH))
                            .h_full()
                            .flex_shrink_0()
                            .border_r_1()
                            .border_b_1()
                            .border_color(rgb(BORDER)),
                    )
                    .child(
                        div()
                            .id("timeline-ruler-pointer-area")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .on_mouse_move(cx.listener(Self::update_pointer_guide))
                            .on_hover(cx.listener(Self::update_pointer_guide_hover))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(scroll_offset_x))
                                    .top_0()
                                    .w(px(timeline_width))
                                    .h_full()
                                    .child(self.timeline_ruler(
                                        duration,
                                        -scroll_offset_x,
                                        viewport_width,
                                        cx,
                                    ))
                                    .child(self.timeline_playhead(cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn timeline_playhead_seconds(&self, cx: &Context<Self>) -> f64 {
        let timeline = self
            .timeline
            .as_ref()
            .expect("timeline view requires timeline state");
        if let PreviewTarget::Timeline { path, player, .. } = &self.preview.target
            && self.project_root.join(path) == timeline.path
        {
            return player.read(cx).backend().position().as_secs_f64();
        }
        timeline.editing_state.seconds(timeline.playhead())
    }

    fn timeline_playhead(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let timeline = self
            .timeline
            .as_ref()
            .expect("timeline view requires timeline state");
        let left = TIMELINE_PADDING
            + self.timeline_playhead_seconds(cx) as f32 * timeline.pixels_per_second;

        // 同一元素既画在标尺浮层里，也画在轨道滚动内容里；后者顶部 RULER_HEIGHT 被标尺浮层遮住。
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(left))
            .child(
                div()
                    .absolute()
                    .top(px(RULER_HEIGHT)) // 光晕只在轨道区，不压标尺文字。
                    .bottom_0()
                    .left(px(-1.0))
                    .w(px(3.0))
                    .bg(rgba(0xf0b75e2e)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(26.0)) // 从标记尖端开始，标记以上不画线。
                    .bottom_0()
                    .left_0()
                    .w(px(1.0))
                    .bg(rgb(ACCENT)),
            )
            .child(
                svg()
                    .path(IconName::Playhead.path())
                    .absolute()
                    .top(px(14.0)) // 位于标尺下半部，避开时间标签。
                    .left(px(-5.5))
                    .w(px(12.0))
                    .h(px(13.0))
                    .text_color(rgb(ACCENT)),
            )
            .into_any_element()
    }

    fn timeline_ruler(
        &self,
        duration: f64,
        scroll_left: f32,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let timeline = self
            .timeline
            .as_ref()
            .expect("timeline view requires timeline state");
        let frame_rate = timeline.editing_state.settings.frame_rate;
        let frames_per_second = frame_rate.frames_per_second();
        let displayed_frames = i64::from(frame_rate.ceil(duration)).max(1);
        let pixels_per_frame = timeline.pixels_per_second / frames_per_second as f32;
        let frame_step = frame_tick_step(pixels_per_frame);
        let visible_start = ((scroll_left - FRAME_TICK_OVERSCAN - TIMELINE_PADDING).max(0.0)
            / pixels_per_frame.max(f32::EPSILON))
        .floor() as i64;
        let visible_end = ((scroll_left + viewport_width + FRAME_TICK_OVERSCAN - TIMELINE_PADDING)
            .max(0.0)
            / pixels_per_frame.max(f32::EPSILON))
        .ceil() as i64;
        let first_frame = visible_start
            .div_euclid(frame_step)
            .saturating_mul(frame_step)
            .max(frame_step);
        let last_frame = visible_end.min(displayed_frames);
        let nominal_fps = frames_per_second.round().max(1.0) as i64;
        let frame_ticks = (first_frame..=last_frame)
            .step_by(frame_step as usize)
            .map(|frame| {
                let emphasized = frame % nominal_fps == 0;
                let medium = !emphasized && frame % 5 == 0;
                let height = if emphasized {
                    12.0
                } else if medium {
                    8.0
                } else {
                    5.0
                };
                div()
                    .absolute()
                    .left(px(TIMELINE_PADDING
                        + frame_rate.seconds(TimelineFrameIndex::from(frame)) as f32
                            * timeline.pixels_per_second))
                    .bottom_0()
                    .h(px(height))
                    .border_l_1()
                    .border_color(rgb(if emphasized {
                        0x5a5a62
                    } else {
                        0x3a3a40
                    }))
            });
        let tick_step = ruler_tick_step(duration, timeline.pixels_per_second);
        let tick_count = (duration / tick_step).ceil() as usize + 1;
        let ruler_ticks = (0..tick_count).map(|index| {
            let time = index as f64 * tick_step;
            div()
                .absolute()
                .left(px(
                    TIMELINE_PADDING + time as f32 * timeline.pixels_per_second
                ))
                .top_0()
                .h_full()
                .border_l_1()
                .border_color(rgb(0x333338))
                .pl_1()
                .font_family("monospace")
                .text_xs()
                .text_color(rgb(MUTED))
                .child(format_time_precise(time))
        });
        div()
            .id("timeline-ruler")
            .on_pinch(cx.listener(pinch_timeline))
            .on_click(cx.listener(|editor, event: &gpui::ClickEvent, window, cx| {
                editor.ui_callback_seek_ruler(event.position().x.into(), window, cx);
            }))
            .on_drag(RulerDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_drag_move(
                cx.listener(|editor, event: &DragMoveEvent<RulerDrag>, window, cx| {
                    editor.ui_callback_seek_ruler(event.event.position.x.into(), window, cx);
                }),
            )
            .relative()
            .w_full()
            .h(px(RULER_HEIGHT))
            .border_b_1()
            .border_color(rgb(BORDER))
            .children(frame_ticks)
            .children(ruler_ticks)
            .into_any_element()
    }

    fn timeline_toolbar(&self, frames_per_second: f64, cx: &mut Context<Self>) -> gpui::AnyElement {
        let timeline = self
            .timeline
            .as_ref()
            .expect("timeline view requires timeline state");
        let selection_active = timeline.interaction.active_tool == TimelineTool::Selection;
        let blade_active = timeline.interaction.active_tool == TimelineTool::Blade;
        div()
            .id("timeline-toolbar")
            .h(px(TIMELINE_HEADER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        toolbar_segment_view()
                            .child(
                                toolbar_segment_item_view(
                                    "timeline-selection-tool",
                                    IconName::Pointer,
                                    selection_active,
                                )
                                .child("Select")
                                .child(toolbar_shortcut_view("V", selection_active))
                                .on_click(cx.listener(
                                    |editor, _, _, cx| {
                                        let Some(timeline) = editor.timeline.as_mut() else {
                                            return;
                                        };
                                        timeline.activate_timeline_tool(TimelineTool::Selection);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                toolbar_segment_item_view(
                                    "timeline-blade-tool",
                                    IconName::Scissors,
                                    blade_active,
                                )
                                .child("Blade")
                                .child(toolbar_shortcut_view("B", blade_active))
                                .on_click(cx.listener(
                                    |editor, _, _, cx| {
                                        let Some(timeline) = editor.timeline.as_mut() else {
                                            return;
                                        };
                                        timeline.activate_timeline_tool(TimelineTool::Blade);
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(toolbar_divider_view(16.0))
                    .child(
                        div()
                            .flex()
                            .font_family("monospace")
                            .text_sm()
                            .child(format_time(self.timeline_playhead_seconds(cx), false))
                            .child(div().text_color(rgb(MUTED)).child(format!(
                                " / {}",
                                format_time(
                                    timeline
                                        .editing_state
                                        .seconds(timeline.editing_state.content_duration()),
                                    false
                                )
                            ))),
                    )
                    .child(toolbar_divider_view(16.0))
                    .child(
                        toolbar_segment_view()
                            .child(
                                toolbar_segment_item_view("add-video-track", IconName::Plus, false)
                                    .child(div().text_color(rgb(TEXT)).child("Video"))
                                    .on_click(cx.listener(|editor, _, _, cx| {
                                        if let Err(error) = editor.add_track(TrackKind::Video) {
                                            log::error!("{error:?}");
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(toolbar_divider_view(14.0))
                            .child(
                                toolbar_segment_item_view("add-audio-track", IconName::Plus, false)
                                    .child(div().text_color(rgb(TEXT)).child("Audio"))
                                    .on_click(cx.listener(|editor, _, _, cx| {
                                        if let Err(error) = editor.add_track(TrackKind::Audio) {
                                            log::error!("{error:?}");
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(toolbar_divider_view(14.0))
                            .child(
                                toolbar_segment_item_view("add-text-track", IconName::Plus, false)
                                    .child(div().text_color(rgb(TEXT)).child("Text"))
                                    .on_click(cx.listener(|editor, _, _, cx| {
                                        if let Err(error) = editor.add_track(TrackKind::Text) {
                                            log::error!("{error:?}");
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(toolbar_divider_view(16.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                toolbar_segment_view().child(
                                    toolbar_segment_item_view(
                                        "toggle-timeline-snapping",
                                        IconName::Snap,
                                        timeline.snapping_enabled,
                                    )
                                    .child("Snap")
                                    .on_click(cx.listener(
                                        |editor, _, _, cx| {
                                            editor.toggle_snapping();
                                            cx.notify();
                                        },
                                    )),
                                ),
                            )
                            .child(
                                toolbar_segment_view().child(
                                    toolbar_segment_item_view(
                                        "toggle-track-magnet",
                                        IconName::Magnet,
                                        timeline.track_magnet_enabled,
                                    )
                                    .child("Magnet")
                                    .on_click(cx.listener(
                                        |editor, _, _, cx| {
                                            editor.toggle_track_magnet();
                                            cx.notify();
                                        },
                                    )),
                                ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .font_family("monospace")
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!("{frames_per_second:.2} fps")),
                    )
                    .child(
                        toolbar_segment_view()
                            .child(
                                toolbar_segment_item_view("zoom-out", IconName::Minus, false)
                                    .on_click(cx.listener(|editor, _, _, cx| {
                                        if editor.timeline.is_none() {
                                            return;
                                        }
                                        let anchor = editor.timeline_playhead_seconds(cx);
                                        let timeline = editor.timeline.as_mut().unwrap();
                                        timeline.zoom(0.8, anchor);
                                        if let Err(error) = timeline.save() {
                                            log::error!("{error:?}");
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(toolbar_divider_view(14.0))
                            .child(
                                div()
                                    .w(px(58.0))
                                    .text_center()
                                    .font_family("monospace")
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(format!("{:.1}px/s", timeline.pixels_per_second)),
                            )
                            .child(toolbar_divider_view(14.0))
                            .child(
                                toolbar_segment_item_view("zoom-in", IconName::Plus, false)
                                    .on_click(cx.listener(|editor, _, _, cx| {
                                        if editor.timeline.is_none() {
                                            return;
                                        }
                                        let anchor = editor.timeline_playhead_seconds(cx);
                                        let timeline = editor.timeline.as_mut().unwrap();
                                        timeline.zoom(1.25, anchor);
                                        if let Err(error) = timeline.save() {
                                            log::error!("{error:?}");
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn frame_tick_step(pixels_per_frame: f32) -> i64 {
    (MIN_FRAME_TICK_SPACING / pixels_per_frame.max(f32::EPSILON))
        .ceil()
        .max(1.0) as i64
}

fn ruler_tick_step(duration: f64, pixels_per_second: f32) -> f64 {
    let spacing_step = MIN_RULER_LABEL_SPACING as f64 / pixels_per_second.max(f32::EPSILON) as f64;
    let count_step = duration.max(0.0) / MAX_RULER_TICKS as f64;
    let minimum_step = spacing_step.max(count_step);

    TICK_STEPS
        .iter()
        .copied()
        .find(|step| *step >= minimum_step)
        .unwrap_or_else(|| {
            let largest_step = *TICK_STEPS
                .last()
                .expect("timeline tick steps are not empty");
            (minimum_step / largest_step).ceil() * largest_step
        })
}

fn toolbar_segment_view() -> gpui::Div {
    div()
        .h_7()
        .p(px(1.0))
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(7.0))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(SURFACE))
}

fn toolbar_segment_item_view(
    id: impl Into<gpui::ElementId>,
    icon: IconName,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    let color = if active {
        ACCENT
    } else {
        MUTED
    };
    div()
        .id(id)
        .h(px(24.0))
        .min_w(px(24.0))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(5.0))
        .cursor(CursorStyle::PointingHand)
        .text_xs()
        .text_color(rgb(color))
        .when(active, |item| item.bg(rgba(0xf0b75e29)))
        .when(!active, |item| {
            item.hover(|style| style.bg(rgb(SURFACE_HOVER)))
        })
        .child(
            svg()
                .path(icon.path())
                .size(px(14.0))
                .text_color(rgb(color)),
        )
}

fn toolbar_shortcut_view(key: &'static str, active: bool) -> gpui::Div {
    div()
        .font_family("monospace")
        .text_size(px(11.0))
        .text_color(if active {
            rgba(0xf0b75e99)
        } else {
            rgba(0x55555eff)
        })
        .child(key)
}

fn toolbar_divider_view(height: f32) -> gpui::Div {
    div().w(px(1.0)).h(px(height)).bg(rgb(BORDER))
}

fn format_time_precise(seconds: f64) -> String {
    let minutes = (seconds / 60.0).floor() as u64;
    let seconds = seconds % 60.0;
    format!("{minutes:02}:{seconds:04.1}")
}

fn finish_clip_move(
    editor: &mut Editor,
    _: &MouseUpEvent,
    _: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(timeline) = editor.timeline.as_mut() else {
        return;
    };
    let Some(drag) = timeline.interaction.clip_move_drag.take() else {
        return;
    };
    timeline.interaction.snap_guide = None;
    if !drag.changed {
        // 没有拖动的点击：只选中被点击的 clip。
        editor.select_only_clip(Some(drag.anchor_clip_id));
    } else if drag.invalid_reason.is_none() {
        editor.emit_event(
            cx,
            AppEvent::Edit(EditAction::MoveClips {
                placements: drag.placements,
            }),
        );
    }
    cx.notify();
}

fn pinch_timeline(
    editor: &mut Editor,
    event: &gpui::PinchEvent,
    _: &mut Window,
    cx: &mut Context<Editor>,
) {
    if editor.timeline.is_none() {
        return;
    }
    let anchor = editor.timeline_playhead_seconds(cx);
    let timeline = editor.timeline.as_mut().unwrap();
    let previous_zoom = timeline.pixels_per_second;
    timeline.zoom(
        (event.delta * TIMELINE_PINCH_SENSITIVITY)
            .exp()
            .clamp(0.5, 2.0),
        anchor,
    );
    if matches!(
        event.phase,
        gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled
    ) && let Err(error) = timeline.save()
    {
        log::error!("Could not save timeline zoom: {error:?}");
    }
    if timeline.pixels_per_second != previous_zoom {
        cx.notify();
    }
    cx.stop_propagation();
}
