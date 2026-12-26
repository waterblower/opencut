use crate::edit_action::EditAction;
use crate::editing::ClipClipboard;
use crate::editor::Editor;
use crate::event_bus::AppEvent;
use crate::preview::PreviewFullscreen;
use crate::preview_events::PreviewEvent;
use crate::timeline_interactions::TimelineTool;
use crate::ui_components;
use gpui::prelude::*;
use gpui::{App, KeyBinding, Window, actions};

pub(crate) const EDITOR_KEY_CONTEXT: &str = "Editor";
const EDITOR_SHORTCUT_CONTEXT: &str = "Editor && !TextInput && !TextArea";

actions!(
    opencut_editor,
    [
        TogglePlayback,
        StepBackwardFrame,
        StepForwardFrame,
        DeleteSelected,
        SplitClip,
        Undo,
        Redo,
        DuplicateSelected,
        CopySelectedClips,
        CutSelectedClips,
        PasteClips,
        SelectAllUnlockedClips,
        SelectClipsRightOfPointer,
        SelectClipsLeftOfPointer,
        ActivateSelectionTool,
        ActivateBladeTool,
        ToggleFullscreen,
        ExitFullscreen,
        ToggleInspector,
        RevealInFinder,
        OpenInDefaultApp
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    ui_components::text_input::bind_keys(cx);
    ui_components::text_area::bind_keys(cx);
    ui_components::text_input_v2::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("space", TogglePlayback, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("left", StepBackwardFrame, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("right", StepForwardFrame, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("backspace", DeleteSelected, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("delete", DeleteSelected, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-b", SplitClip, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-z", Undo, Some("Editor && !TextInput")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Editor && !TextInput")),
        KeyBinding::new("cmd-d", DuplicateSelected, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-c", CopySelectedClips, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-x", CutSelectedClips, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-v", PasteClips, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new(
            "cmd-a",
            SelectAllUnlockedClips,
            Some(EDITOR_SHORTCUT_CONTEXT),
        ),
        KeyBinding::new(
            "]",
            SelectClipsRightOfPointer,
            Some(EDITOR_SHORTCUT_CONTEXT),
        ),
        KeyBinding::new(
            "】", // 中文输入法下 ] 键产生的符号
            SelectClipsRightOfPointer,
            Some(EDITOR_SHORTCUT_CONTEXT),
        ),
        KeyBinding::new("[", SelectClipsLeftOfPointer, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new(
            "【", // 中文输入法下 [ 键产生的符号
            SelectClipsLeftOfPointer,
            Some(EDITOR_SHORTCUT_CONTEXT),
        ),
        KeyBinding::new("v", ActivateSelectionTool, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("b", ActivateBladeTool, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("f", ToggleFullscreen, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("escape", ExitFullscreen, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new("cmd-alt-i", ToggleInspector, None),
        KeyBinding::new("cmd-alt-r", RevealInFinder, Some(EDITOR_SHORTCUT_CONTEXT)),
        KeyBinding::new(
            "ctrl-shift-enter",
            OpenInDefaultApp,
            Some(EDITOR_SHORTCUT_CONTEXT),
        ),
    ]);
    cx.on_action::<ToggleInspector>(|_, cx| {
        let Some(window) = cx.active_window() else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            crate::gpui_inspector::toggle(window, cx)
        });
    });
}

impl Editor {
    pub(crate) fn action_toggle_playback(
        &mut self,
        _: &TogglePlayback,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emit_event(cx, AppEvent::Preview(PreviewEvent::TogglePlayback));
        cx.notify();
    }

    pub(crate) fn action_step_backward_frame(
        &mut self,
        _: &StepBackwardFrame,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.step_playhead(-1) {
            log::error!("{error:?}");
        }
        cx.notify();
    }

    pub(crate) fn action_step_forward_frame(
        &mut self,
        _: &StepForwardFrame,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.step_playhead(1) {
            log::error!("{error:?}");
        }
        cx.notify();
    }

    pub(crate) fn action_delete_selected(
        &mut self,
        _: &DeleteSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_ref() else {
            return;
        };
        if !timeline.selected_clips_editable() {
            return;
        }
        let clip_ids = timeline.interaction.selected_clip_ids.clone();
        let magnet_enabled = timeline.track_magnet_enabled;
        self.emit_event(
            cx,
            AppEvent::Edit(EditAction::RemoveClips {
                clip_ids,
                close_track_gaps: magnet_enabled,
            }),
        );
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
        cx.notify();
    }

    pub(crate) fn action_split_clip(
        &mut self,
        _: &SplitClip,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let position = match timeline.interaction.active_tool {
            TimelineTool::Selection => timeline.playhead(),
            TimelineTool::Blade => match timeline.interaction.pointer_guide {
                Some(position) => position,
                None => return, // 指针尚未移到时间线上，pointer_guide 还没出现。
            },
        };
        if let Err(error) = timeline.blade_at(position) {
            log::error!("{error:?}");
        }
        cx.notify();
    }

    pub(crate) fn action_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_event(cx, AppEvent::Edit(EditAction::Undo));
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
    }

    pub(crate) fn action_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.emit_event(cx, AppEvent::Edit(EditAction::Redo));
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
    }

    pub(crate) fn action_duplicate_selected(
        &mut self,
        _: &DuplicateSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.duplicate_selected() {
            log::error!("{error:?}");
        }
        cx.notify();
    }

    pub(crate) fn action_copy_selected_clips(
        &mut self,
        _: &CopySelectedClips,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_selected_clips();
        cx.notify();
    }

    pub(crate) fn action_cut_selected_clips(
        &mut self,
        _: &CutSelectedClips,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_ref() else {
            return;
        };
        if !timeline.selected_clips_editable() {
            eprintln!("Cannot cut clips from a locked track.");
            return;
        }
        let Some(clipboard) = ClipClipboard::from_selection(
            timeline.path.clone(),
            &timeline.editing_state,
            &timeline.interaction.selected_clip_ids,
            timeline.interaction.selected_clip_id,
        ) else {
            return;
        };
        let clip_ids = timeline.interaction.selected_clip_ids.clone();
        self.clipboard = Some(clipboard);
        self.emit_event(
            cx,
            AppEvent::Edit(EditAction::RemoveClips {
                clip_ids,
                close_track_gaps: false,
            }),
        );
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
        cx.notify();
    }

    pub(crate) fn action_paste_clips(
        &mut self,
        _: &PasteClips,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.paste_clips(cx) {
            log::error!("{error:?}");
        }
        cx.notify();
    }

    pub(crate) fn action_select_clips_right_of_pointer(
        &mut self,
        _: &SelectClipsRightOfPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let pointer = window.mouse_position();
        let bounds = timeline.h_scroll.bounds();
        if !bounds.contains(&pointer) {
            return;
        }
        let content_x = f32::from(pointer.x - bounds.left() - timeline.h_scroll.offset().x)
            - crate::layout::TIMELINE_PADDING;
        let cursor_seconds = content_x.max(0.0) as f64 / timeline.pixels_per_second as f64;
        timeline.interaction.selected_clip_ids = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| {
                timeline
                    .editing_state
                    .seconds(clip.timeline_end(timeline.editing_state.settings.frame_rate))
                    > cursor_seconds
                    && timeline
                        .editing_state
                        .track(clip.track_id())
                        .is_some_and(|track| !track.locked)
            })
            .map(|clip| clip.id())
            .collect();
        timeline.interaction.selected_clip_id = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
            .min_by_key(|clip| clip.timeline_start())
            .map(|clip| clip.id());
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
        cx.notify();
    }

    pub(crate) fn action_select_clips_left_of_pointer(
        &mut self,
        _: &SelectClipsLeftOfPointer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        let pointer = window.mouse_position();
        let bounds = timeline.h_scroll.bounds();
        if !bounds.contains(&pointer) {
            return;
        }
        let content_x = f32::from(pointer.x - bounds.left() - timeline.h_scroll.offset().x)
            - crate::layout::TIMELINE_PADDING;
        let cursor_seconds = content_x.max(0.0) as f64 / timeline.pixels_per_second as f64;
        timeline.interaction.selected_clip_ids = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| {
                timeline.editing_state.seconds(clip.timeline_start()) < cursor_seconds
                    && timeline
                        .editing_state
                        .track(clip.track_id())
                        .is_some_and(|track| !track.locked)
            })
            .map(|clip| clip.id())
            .collect();
        timeline.interaction.selected_clip_id = timeline
            .editing_state
            .clips
            .iter()
            .filter(|clip| timeline.interaction.selected_clip_ids.contains(&clip.id()))
            .max_by_key(|clip| clip.timeline_start())
            .map(|clip| clip.id());
        self.property_panel_state.transform_input_clip_id = None;
        self.property_panel_state.text_input_clip_id = None;
        cx.notify();
    }

    pub(crate) fn action_select_all_unlocked_clips(
        &mut self,
        _: &SelectAllUnlockedClips,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_all_unlocked_clips();
        cx.notify();
    }

    pub(crate) fn action_activate_selection_tool(
        &mut self,
        _: &ActivateSelectionTool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        timeline.activate_timeline_tool(TimelineTool::Selection);
        cx.notify();
    }

    pub(crate) fn action_activate_blade_tool(
        &mut self,
        _: &ActivateBladeTool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(timeline) = self.timeline.as_mut() else {
            return;
        };
        timeline.activate_timeline_tool(TimelineTool::Blade);
        cx.notify();
    }

    pub(crate) fn action_toggle_fullscreen(
        &mut self,
        _: &ToggleFullscreen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.preview.fullscreen {
            PreviewFullscreen::Off if window.is_fullscreen() => {
                self.preview.fullscreen = PreviewFullscreen::On {
                    restore_window: false,
                };
                cx.notify();
            }
            PreviewFullscreen::Off => {
                window.toggle_fullscreen();
                self.preview.fullscreen = PreviewFullscreen::Entering;
                cx.notify();
            }
            PreviewFullscreen::Entering | PreviewFullscreen::On { .. } => {
                self.action_exit_fullscreen(&ExitFullscreen, window, cx);
            }
        }
    }

    pub(crate) fn action_exit_fullscreen(
        &mut self,
        _: &ExitFullscreen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore_window = match self.preview.fullscreen {
            PreviewFullscreen::Off => return,
            PreviewFullscreen::Entering => true,
            PreviewFullscreen::On { restore_window } => restore_window,
        };
        if restore_window && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.preview.fullscreen = PreviewFullscreen::Off;
        cx.notify();
    }

    pub(crate) fn action_toggle_inspector(
        &mut self,
        _: &ToggleInspector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::gpui_inspector::toggle(window, cx);
    }
}
