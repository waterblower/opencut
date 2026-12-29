use crate::clip_placement::validate_clip_placement;
use crate::dialog_missing_media::missing_media_dialog;
use crate::edit_action::{EditAction, edit_timeline};
use crate::editing::new_track;
use crate::editor::Editor;
use crate::explorer_drag::AssetBeingDragged;
use crate::explorer_file_entry::select_preview_file;
use crate::export_window::{ExportState, ExportWindow};
use crate::global_settings::GlobalEditorSettings;
use crate::layout::{RULER_HEIGHT, TIMELINE_PADDING, TRACK_HEIGHT, track_index_at_y};
use crate::preview::{PreviewTarget, timeline_preview_target};
use crate::preview_events::PreviewEvent;
use ::timeline::{Asset, MediaKind, TimelineEditingState};
use tokio_util::task::AbortOnDropHandle;

use crate::project_settings::{ProjectLocalSettings, save_project_local_settings};
use crate::property_panel::{PropertyPanel, current_property_panel};
use crate::property_panel_srt_file::srt_file_panel;
use crate::property_panel_text::text_clip_panel;
use crate::property_panel_video_clip::video_clip_panel;
use crate::property_panel_video_file::VideoFilePanel;
use crate::srt::{srt_text_clips, text_track_to_srt};
use crate::timeline::{DropPreview, PreviewDropAsset, TimelineFrameIndex, TimelineRuntimeState};
use crate::timeline_clip::{AudioClipProperties, Clip, VideoClip, VideoClipProperties};
use crate::timeline_document::{relative_asset_path, resolve_asset_path};
use crate::track::{Track, TrackKind};
use crate::transcription_window;
use crate::transcription_window::{TranscriptionScope, TranscriptionStage, TranscriptionWindow};
use crate::ui_components::{HorizontalSplitState, VerticalSplitState};
use crate::{OpenProject, open_editor_window, quit_after_last_window};
use ::waveform::generate_waveform;
use anyhow::{Context as _, Result, anyhow, bail};
use engine::export::{
    ExportCompletion, ExportControl, ExportOption, export_text_system, export_timeline,
    mix_timeline_audio_mono,
};
use engine::media_asset::probe_media_duration;
use gpui::prelude::*;
use gpui::{
    AsyncApp, Bounds, Entity, EventEmitter, MouseMoveEvent, PathPromptOptions, Pixels, WeakEntity,
};
use platform_fs::move_to_trash;
use player_ui::Seeker;
use player_ui::timeline_player::TimelinePlayer;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use timeline::TimelineSerialization;
use ulid::Ulid;

pub(crate) struct EventBus;

#[derive(Clone, Debug)]
pub(crate) enum AppEvent {
    OpenExportWindow {
        timeline_path: PathBuf,
    },
    ExportTimeline {
        timeline_path: PathBuf,
        document: TimelineSerialization,
        output_path: PathBuf,
        video_bitrate: u64,
        overwrite: bool,
        subtitle_track_ids: Vec<Ulid>,
        export_window: WeakEntity<ExportWindow>,
        control: Arc<ExportControl>,
    },
    Preview(PreviewEvent),
    /// The user chose Relink Media… on an offline clip.
    RelinkMediaRequested,
    /// The user chose Relink media for one missing file in the dialog.
    RelinkMediaFileChosen {
        asset_id: Ulid,
    },
    /// The user dismissed the missing media dialog.
    MissingMediaDialogClosed,
    /// The user chose Move to Trash for a file or folder in the explorer.
    MoveToTrash {
        relative_path: PathBuf, // 相对于项目根目录
    },
    /// The user confirmed moving the open timeline to Trash.
    ActiveTimelineTrashConfirmed,
    GenerationWaveformForTimeline {
        timeline: TimelineEditingState,
        timeline_directory: PathBuf,
    },
    SwitchProject {
        project_path: PathBuf,
    },
    OpenTranscribeWindow {
        audio_source_path: PathBuf, // 音频、视频或时间线文件的绝对路径。
        scope: TranscriptionScope,
        project_root: PathBuf,
    },
    /// Transcribe the file at this absolute path within `scope`.
    Transcribe {
        source_path: PathBuf,
        scope: TranscriptionScope,
        project_root: PathBuf,
        window: WeakEntity<TranscriptionWindow>,
    },
    HorizontalSplitResized(HorizontalSplitState),
    VerticalSplitResized(VerticalSplitState),
    Edit(EditAction),
    /// The timeline file at `path` may have changed on disk, including through the editor's own saves.
    TimelineFileChanged {
        path: PathBuf,
    },
    DragStarted(AssetBeingDragged),
    DragMove(AssetDragMoveEvent),
    DragDrop,
    OpenTimeline {
        path: PathBuf,
    },
    TimelineSeek {
        frame_index: TimelineFrameIndex,
    },
    RefreshPropertyPanel,
    TextClipSelected {
        clip_id: Ulid,
    },
    VideoClipSelected {
        clip_id: Ulid,
    },
    VideoFileSelected {
        path: PathBuf, // 相对于项目根目录
        size_bytes: Option<u64>,
    },
    SrtFileSelected {
        path: PathBuf, // 相对于项目根目录
    },
    WaveformsGeneration {
        paths: Vec<PathBuf>, // 素材的绝对路径
    },
}

pub(crate) async fn handle_event(
    cx: &mut AsyncApp,
    project: Entity<OpenProject>,
    event_bus: Entity<EventBus>,
    event: AppEvent,
) {
    log::debug!("handle_event: {event:?}");
    match event {
        AppEvent::ExportTimeline {
            timeline_path,
            document,
            output_path,
            video_bitrate,
            overwrite,
            subtitle_track_ids,
            export_window,
            control,
        } => {
            // macOS 平台必须在主线程创建；线程安全的文字系统交给导出线程。
            let platform_text_system = cx.update(|_| export_text_system());
            // HeadlessAppContext 会在线程上安装 GPUI profiler，不能在 GPUI 已开始计时的任务中创建。
            let export = tokio::task::spawn_blocking(move || {
                let directory = timeline_path
                    .parent()
                    .context("Timeline path has no parent directory")?;
                let completion = export_timeline(
                    &document,
                    &output_path,
                    &ExportOption {
                        project_root: directory.to_path_buf(),
                        video_bitrate,
                        overwrite,
                    },
                    platform_text_system,
                    &control,
                )?;
                match completion {
                    ExportCompletion::Stopped => {
                        return Ok(completion); // 停止的导出不留下字幕文件
                    }
                    ExportCompletion::Completed => {
                        let output_stem = output_path
                            .file_stem()
                            .context("Export path has no file name")?
                            .to_string_lossy();
                        let tracks = &document.editing_state.tracks;
                        for track in tracks
                            .iter()
                            .filter(|track| subtitle_track_ids.contains(&track.id))
                        {
                            let srt = text_track_to_srt(&document.editing_state, track.id)?;
                            let srt_path = output_path
                                .with_file_name(format!("{output_stem}_{}.srt", track.name));
                            srt.write_to(&srt_path, overwrite)?;
                        }
                    }
                }
                anyhow::Ok(completion)
            });
            let result = match export.await {
                Ok(result) => result,
                Err(error) => Err(anyhow!(error).context("Export worker failed")),
            };
            let state = match result {
                Ok(ExportCompletion::Completed) => ExportState::Complete,
                Ok(ExportCompletion::Stopped) => ExportState::Stopped,
                Err(error) => {
                    log::error!("Could not export timeline: {error:?}");
                    ExportState::Failed
                }
            };
            let _ = export_window.update(cx, |view, cx| {
                view.state = state;
                cx.notify();
            });
        }
        AppEvent::OpenTranscribeWindow {
            audio_source_path: source_path,
            scope,
            project_root,
        } => {
            let audio_duration = match scope {
                TranscriptionScope::Clip(range) => {
                    range.end.saturating_sub(range.start).as_secs_f64()
                }
                TranscriptionScope::File => match probe_media_duration(&source_path) {
                    Ok(duration) => duration,
                    Err(error) => {
                        log::error!("Could not open transcription window: {error:?}");
                        return;
                    }
                },
                TranscriptionScope::Timeline => match TimelineSerialization::load(&source_path) {
                    Ok(document) => document
                        .editing_state
                        .settings
                        .frame_rate
                        .duration(TimelineFrameIndex::from(document.frame_count()))
                        .as_secs_f64(),
                    Err(error) => {
                        log::error!("Could not open transcription window: {error:?}");
                        return;
                    }
                },
            };
            let opening = cx.update(|cx| {
                transcription_window::open(
                    source_path,
                    scope,
                    audio_duration,
                    project_root,
                    event_bus,
                    cx,
                )
            });
            if let Err(error) = match opening {
                Ok(task) => task.await,
                Err(error) => Err(error),
            } {
                log::error!("Could not open transcription window: {error:?}");
            }
        }
        AppEvent::Transcribe {
            source_path,
            scope,
            project_root,
            window,
        } => {
            let Some(view) = window.upgrade() else {
                return;
            };
            if view.read_with(cx, |view, _| view.stage.is_running()) {
                return;
            }
            view.update(cx, |view, cx| {
                view.stage = TranscriptionStage::Preparing;
                view.started = std::time::Instant::now();
                cx.notify();
                view.task = Some(cx.spawn(async move |view, cx| {
                    let refresh = view.update(cx, |_, cx| {
                        cx.spawn(async move |view, cx| {
                            loop {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(250))
                                    .await;
                                if view.update(cx, |_, cx| cx.notify()).is_err() {
                                    break;
                                }
                            }
                        })
                    });
                    let result: Result<PathBuf> = async {
                        // 先确定输出路径，避免解码和付费请求之后才失败。
                        let stem = source_path
                            .file_stem()
                            .context("Transcription source has no filename")?
                            .to_string_lossy();
                        let file_name = match scope {
                            TranscriptionScope::Clip(range) => {
                                format!("{stem}_{}.srt", range.clip_id)
                            }
                            TranscriptionScope::File | TranscriptionScope::Timeline => {
                                format!("{stem}.srt")
                            }
                        };
                        let srt_path = project_root.join(file_name);
                        let (wav, api_key) = AbortOnDropHandle::new(tokio::spawn(async move {
                            let settings = GlobalEditorSettings::load()?;
                            log::info!(
                                "Transcribing audio with MiniMax: {}",
                                source_path.display()
                            );
                            let wav = match scope {
                                TranscriptionScope::Clip(range) => {
                                    transcribe::audio::extract_audio_range_as_wav(
                                        &source_path,
                                        range.start,
                                        range.end,
                                    )?
                                }
                                TranscriptionScope::File => {
                                    transcribe::audio::extract_audio_as_wav(&source_path)?
                                }
                                TranscriptionScope::Timeline => {
                                    let document = TimelineSerialization::load(&source_path)?;
                                    let timeline_directory = source_path
                                        .parent()
                                        .context("Timeline path has no parent directory")?;
                                    let pcm = mix_timeline_audio_mono(
                                        &document.editing_state,
                                        timeline_directory,
                                        16_000,
                                    )?;
                                    let mut wav = vec![0_u8; 44];
                                    for sample in pcm {
                                        wav.extend_from_slice(&sample.to_le_bytes());
                                    }
                                    transcribe::audio::write_wav_header(wav)?
                                }
                            };
                            Ok::<_, anyhow::Error>((wav, settings.minimax_api_key))
                        }))
                        .await
                        .context("Audio preparation task failed")??;
                        view.update(cx, |view, cx| {
                            view.stage = TranscriptionStage::Transcribing;
                            cx.notify();
                        })?;
                        let srt = AbortOnDropHandle::new(tokio::spawn(async move {
                            let srt = transcribe::transcribe_wav(
                                wav,
                                &api_key,
                                &transcribe::Options::default(),
                            )
                            .await?;
                            transcribe::subtitles::merge_srt_sections(&srt)
                        }))
                        .await
                        .context("Transcription task failed")??;
                        view.update(cx, |view, cx| {
                            view.stage = TranscriptionStage::Saving;
                            cx.notify();
                        })?;
                        cx.background_executor()
                            .spawn(async move {
                                srt.write_to(&srt_path, true)?;
                                Ok(srt_path)
                            })
                            .await
                    }
                    .await;
                    drop(refresh);
                    let stage = match result {
                        Ok(path) => TranscriptionStage::Complete(path),
                        Err(error) => {
                            log::error!("SRT generation failed: {error:?}");
                            TranscriptionStage::Failed(format!("{error:#}"))
                        }
                    };
                    let _ = view.update(cx, |view, cx| {
                        view.stage = stage;
                        cx.notify();
                    });
                }));
            });
        }

        AppEvent::SwitchProject { project_path } => {
            let root = match std::fs::canonicalize(&project_path) {
                Ok(root) => root,
                Err(error) => panic!("could not open {}: {error}", project_path.display()),
            };
            let ready = project.update(cx, |project, cx| {
                match project.window.update(cx, |editor, _, cx| {
                    match editor.prepare_project_switch() {
                        Ok(()) => true,
                        Err(error) => {
                            log::error!(
                                "Could not save timeline before switching projects: {error:?}"
                            );
                            cx.notify();
                            false
                        }
                    }
                }) {
                    Ok(ready) => ready,
                    Err(error) => panic!("could not reach the editor: {error}"),
                }
            });
            if !ready {
                return;
            }
            let window = match open_editor_window(root.clone(), event_bus, cx).await {
                Ok(window) => window,
                Err(error) => {
                    log::error!("Could not open editor window: {error:?}");
                    return;
                }
            };
            project.update(cx, |project, cx| {
                drop(project.close_subscription.take());
                if let Err(error) = project
                    .window
                    .update(cx, |_, window, _| window.remove_window())
                {
                    panic!("could not close editor: {error}");
                }
                project.window = window;
                project.close_subscription = Some(cx.on_window_closed(quit_after_last_window));
                if let Err(error) = project
                    .window
                    .update(cx, |editor, _, cx| editor.schedule_project_waveforms(cx))
                {
                    panic!("could not reach the editor: {error}");
                }
            });
            let mut settings = match GlobalEditorSettings::load() {
                Ok(settings) => settings,
                Err(error) => {
                    log::error!("Could not load settings: {error:?}");
                    return;
                }
            };
            settings.project_root = root;
            if let Err(error) = settings.save() {
                panic!("could not save project settings: {error}");
            }
        }
        event => {
            let window = project.read_with(cx, |project, _| project.window);
            let editor = match window.entity(cx) {
                Ok(editor) => editor,
                Err(error) => {
                    log::error!("Could not find the editor window: {error:?}");
                    return;
                }
            };
            if let Err(error) = handle_app_event(editor, event, cx).await {
                log::error!("Could not handle the event: {error:?}");
            }
        }
    }
}

async fn handle_app_event(
    editor: Entity<Editor>,
    event: AppEvent,
    cx: &mut AsyncApp,
) -> Result<()> {
    match event {
        AppEvent::OpenExportWindow { timeline_path } => {
            editor
                .update(cx, |editor, cx| {
                    editor.open_export_window(timeline_path, cx)
                })?
                .await?;
        }
        AppEvent::Preview(preview_event) => match preview_event {
            PreviewEvent::SelectFile(path) => {
                select_preview_file(editor, path, cx).await?;
            }
            PreviewEvent::TogglePlayback => {
                editor.update(cx, |editor, cx| -> Result<()> {
                    editor.toggle_preview_playback(cx)?;
                    cx.notify();
                    Ok(())
                })?;
            }
        },
        AppEvent::RelinkMediaRequested => {
            editor.update(cx, |editor, cx| -> Result<()> {
                let timeline = editor
                    .timeline
                    .as_ref()
                    .context("Relink Media… needs an open timeline")?;
                editor.missing_media_dialog = Some(missing_media_dialog(timeline));
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::RelinkMediaFileChosen { asset_id } => {
            let selection = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Relink media".into()),
                })
            });
            #[rustfmt::skip]
            let media_path = match selection.await {
                Ok(Ok(Some(paths))) => {
                    match paths.into_iter().next() {
                        Some(path) => {
                            path
                        }
                        None => {
                            bail!("The file picker returned no path")
                        }
                    }
                }
                Ok(Ok(None)) => {
                    return Ok(()); // 用户取消
                }
                Ok(Err(error)) => {
                    return Err(error.context("choosing a file to relink"));
                }
                Err(error) => {
                    return Err(anyhow!("file picker closed unexpectedly: {error}"));
                }
            };
            let path = editor.update(cx, |editor, _| -> Result<PathBuf> {
                let timeline = editor
                    .timeline
                    .as_ref()
                    .context("Relink media needs an open timeline")?;
                let timeline_directory = timeline
                    .path
                    .parent()
                    .context("Timeline path has no parent directory")?;
                Ok(relative_asset_path(timeline_directory, &media_path))
            })?;
            handle_app_event_edit(
                &editor,
                EditAction::UpdateAssetPaths {
                    paths: vec![(asset_id, path)],
                },
                cx,
            )?;
            let paths = editor.update(cx, |editor, _| -> Result<Vec<PathBuf>> {
                let timeline = editor
                    .timeline
                    .as_ref()
                    .context("Relink media needs an open timeline")?;
                let timeline_directory = timeline
                    .path
                    .parent()
                    .context("Timeline path has no parent directory")?;
                Ok(timeline_waveform_paths(
                    &timeline.editing_state,
                    timeline_directory,
                ))
            })?;
            generate_waveforms(&editor, paths, cx).await;
        }
        AppEvent::GenerationWaveformForTimeline {
            timeline,
            timeline_directory,
        } => {
            let paths = timeline_waveform_paths(&timeline, &timeline_directory);
            generate_waveforms(&editor, paths, cx).await;
        }
        AppEvent::WaveformsGeneration { paths } => {
            generate_waveforms(&editor, paths, cx).await;
        }
        AppEvent::MissingMediaDialogClosed => {
            editor.update(cx, |editor, cx| {
                editor.missing_media_dialog = None;
                cx.notify();
            });
        }
        AppEvent::MoveToTrash { relative_path } => {
            editor.update(cx, |editor, cx| -> Result<()> {
                // The project root is the workspace itself, not an entry within it.
                if relative_path.as_os_str().is_empty() {
                    bail!("The project folder cannot be moved to Trash here.");
                }
                let path = editor.project_root.join(&relative_path);
                if editor
                    .timeline
                    .as_ref()
                    .is_some_and(|timeline| timeline.path.starts_with(&path))
                {
                    bail!("The active timeline cannot be moved to Trash.");
                }
                let display_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| relative_path.display().to_string());
                if let Err(error) = move_to_trash(&path) {
                    return Err(anyhow!("Could not move {display_name} to Trash: {error}"));
                }
                editor
                    .explorer
                    .expanded_directories
                    .retain(|directory| !directory.starts_with(&relative_path));
                editor.explorer.selected_file = None;
                editor.property_panel = current_property_panel(editor);
                editor.explorer.search_query = None;
                editor.explorer.search_results.clear();
                editor.explorer.search_pending = false;
                editor.explorer.refresh_file_tree(&editor.project_root)?;
                editor.save_explorer_expansion()?;
                editor.schedule_explorer_search(cx);
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::ActiveTimelineTrashConfirmed => {
            editor.update(cx, |editor, cx| -> Result<()> {
                editor.trash_active_timeline(cx)?;
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::SwitchProject { .. }
        | AppEvent::OpenTranscribeWindow { .. }
        | AppEvent::Transcribe { .. }
        | AppEvent::ExportTimeline { .. } => {
            editor.update(cx, |_, cx| cx.notify());
        }
        AppEvent::HorizontalSplitResized(state) => {
            editor.update(cx, |editor, cx| -> Result<()> {
                save_project_local_settings(
                    &editor.project_root,
                    &ProjectLocalSettings {
                        active_timeline: editor.timeline.as_ref().and_then(|timeline| {
                            timeline
                                .path
                                .strip_prefix(&editor.project_root)
                                .ok()
                                .map(Path::to_path_buf)
                        }),
                        upper_space_split_state: state,
                        workspace_split_state: editor.workspace_split_state.read(cx).clone(),
                    },
                )?;
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::VerticalSplitResized(state) => {
            editor.update(cx, |editor, cx| -> Result<()> {
                save_project_local_settings(
                    &editor.project_root,
                    &ProjectLocalSettings {
                        active_timeline: editor.timeline.as_ref().and_then(|timeline| {
                            timeline
                                .path
                                .strip_prefix(&editor.project_root)
                                .ok()
                                .map(Path::to_path_buf)
                        }),
                        upper_space_split_state: editor.upper_split_state.read(cx).clone(),
                        workspace_split_state: state,
                    },
                )?;
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::Edit(edit_action) => {
            handle_app_event_edit(&editor, edit_action, cx)?;
        }
        AppEvent::TimelineFileChanged { path } => {
            let state_before_read =
                editor.update(cx, |editor, _| match editor.timeline.as_ref() {
                    Some(timeline) if timeline.path == path => {
                        serde_json::to_value(&timeline.editing_state).map(Some)
                    }
                    Some(_) | None => Ok(None), // 事件发出后已切换或关闭时间线
                })?;
            let Some(state_before_read) = state_before_read else {
                return Ok(());
            };
            let contents = match tokio::fs::read_to_string(&path).await {
                Ok(contents) => contents,
                // 文件被外部删除时保留内存中的内容，下次保存会重新创建它。
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
                Err(error) => {
                    return Err(error).context(format!("Reading timeline {}", path.display()));
                }
            };
            let external_edit =
                editor.update(cx, |editor, _| -> Result<Option<TimelineEditingState>> {
                    let Some(timeline) = editor.timeline.as_ref() else {
                        return Ok(None);
                    };
                    // 读取期间可能切换了时间线；只替换 path 对应的那一个。
                    if timeline.path != path {
                        return Ok(None);
                    }
                    // 这两种拖动先改内存、松开时才保存，期间内存与文件不同并不代表文件被外部修改。
                    if timeline.clip_trim_drag.is_some() || timeline.text_drag.is_some() {
                        return Ok(None);
                    }
                    // 比较序列化后的值：字幕背景的不透明度保存时会舍入，内存值与读回的值可能不同。
                    let current_state = serde_json::to_value(&timeline.editing_state)?;
                    // 读取期间有新的编辑，读到的内容可能已过时；那次编辑的保存会再次触发本事件。
                    if current_state != state_before_read {
                        return Ok(None);
                    }
                    let file_state = serde_json::from_str::<TimelineSerialization>(&contents)
                        .context(format!("Parsing timeline JSON {}", path.display()))?
                        .editing_state;
                    // 编辑器自己的保存也会触发本事件，此时两者相同。
                    if serde_json::to_value(&file_state)? == current_state {
                        return Ok(None);
                    }
                    Ok(Some(file_state))
                })?;
            let Some(new_editing_state) = external_edit else {
                return Ok(());
            };
            handle_app_event_edit(
                &editor,
                EditAction::ReplaceTimeline {
                    timeline: new_editing_state,
                },
                cx,
            )
            .context(format!("Loading external changes to {}", path.display()))?;
            editor.update(cx, |editor, cx| {
                editor.property_panel_state.transform_input_clip_id = None;
                editor.property_panel_state.text_input_clip_id = None;
                editor.schedule_active_timeline_waveforms(cx);
            });
        }
        AppEvent::DragStarted(asset) => {
            editor.update(cx, |editor, cx| {
                editor.active_asset_drag = asset;
                cx.notify();
            });
        }
        AppEvent::RefreshPropertyPanel => {
            editor.update(cx, |editor, cx| {
                editor.property_panel = current_property_panel(editor);
                cx.notify();
            });
        }
        AppEvent::TextClipSelected { clip_id } => {
            editor.update(cx, |editor, cx| -> Result<()> {
                let timeline = editor.timeline.as_ref().context("No timeline is open")?;
                let Some(Clip::Text(clip)) = timeline.editing_state.clip(clip_id) else {
                    bail!("Text clip {clip_id} no longer exists");
                };
                editor.property_panel = PropertyPanel::TextClip(text_clip_panel(
                    &timeline.editing_state,
                    clip,
                    editor.event_bus.clone(),
                    editor.focus_handle.clone(),
                ));
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::VideoClipSelected { clip_id } => {
            editor.update(cx, |editor, cx| -> Result<()> {
                let timeline = editor.timeline.as_ref().context("No timeline is open")?;
                let Some(Clip::Video(clip)) = timeline.editing_state.clip(clip_id) else {
                    bail!("Video clip {clip_id} no longer exists");
                };
                editor.property_panel = PropertyPanel::VideoClip(video_clip_panel(
                    &timeline.editing_state,
                    clip,
                    editor.event_bus.clone(),
                    editor.focus_handle.clone(),
                ));
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::VideoFileSelected { path, size_bytes } => {
            editor.update(cx, |editor, cx| {
                editor.property_panel = PropertyPanel::VideoFile(VideoFilePanel {
                    path: editor.project_root.join(path),
                    size_bytes,
                });
                cx.notify();
            });
        }
        AppEvent::SrtFileSelected { path } => {
            editor.update(cx, |editor, cx| {
                editor.property_panel =
                    PropertyPanel::SrtFile(srt_file_panel(editor.project_root.join(path)));
                cx.notify();
            });
        }
        AppEvent::DragMove(event) => {
            editor.update(cx, |editor, cx| {
                let Some(timeline) = editor.timeline.as_mut() else {
                    return;
                };
                let (new_preview_drop_asset, new_snap_guide) =
                    (|timeline: &TimelineRuntimeState| {
                        let pointer = event.event.position;
                        if !event.bounds.contains(&pointer) {
                            return (None, None);
                        }
                        let track_index = track_index_at_y(
                            f32::from(pointer.y),
                            f32::from(event.bounds.top()) + RULER_HEIGHT,
                            TRACK_HEIGHT,
                        );
                        let Ok(target_track_index) = usize::try_from(track_index) else {
                            return (None, None);
                        };
                        let local_x = f32::from(pointer.x) - f32::from(event.bounds.left());
                        let raw_start = timeline.editing_state.nearest_time(
                            ((local_x - TIMELINE_PADDING) / timeline.pixels_per_second).max(0.0)
                                as f64,
                        );
                        let (start_time, snap_guide) = match &editor.active_asset_drag {
                            AssetBeingDragged::Media(asset)
                                if matches!(
                                    asset.metadata.kind(),
                                    MediaKind::Video | MediaKind::Audio
                                ) =>
                            {
                                let duration = timeline
                                    .editing_state
                                    .nearest_time(asset.metadata.duration().unwrap_or(0.0))
                                    .max(TimelineFrameIndex::ONE_FRAME);
                                timeline.snap_clip_start_ignoring(
                                    raw_start,
                                    duration,
                                    &HashSet::new(),
                                )
                            }
                            AssetBeingDragged::Media(_) | AssetBeingDragged::Srt(_) => {
                                (raw_start, None)
                            }
                            AssetBeingDragged::None => return (None, None),
                        };
                        let drop_preview =
                            match timeline.editing_state.tracks.get(target_track_index) {
                                Some(track) => DropPreview::ExistingTrack(PreviewDropAsset {
                                    track_id: track.id,
                                    start_time,
                                    asset: editor.active_asset_drag.clone(),
                                }),
                                None => {
                                    // 指针在所有轨道下方：落下时新建轨道。
                                    let track_kind = match &editor.active_asset_drag {
                                        AssetBeingDragged::Media(asset) => {
                                            match asset.metadata.kind() {
                                                MediaKind::Video => TrackKind::Video,
                                                MediaKind::Audio => TrackKind::Audio,
                                                MediaKind::Image => return (None, None),
                                            }
                                        }
                                        AssetBeingDragged::Srt(_) => TrackKind::Text,
                                        AssetBeingDragged::None => return (None, None),
                                    };
                                    let track =
                                        new_track(&timeline.editing_state.tracks, track_kind);
                                    DropPreview::NewTrack {
                                        preview: PreviewDropAsset {
                                            track_id: track.id,
                                            start_time,
                                            asset: editor.active_asset_drag.clone(),
                                        },
                                        track,
                                    }
                                }
                            };
                        let valid_snap_guide = if drop_preview
                            .validate_placement(&timeline.editing_state)
                            .is_ok()
                        {
                            snap_guide
                        } else {
                            None
                        };
                        (Some(drop_preview), valid_snap_guide)
                    })(timeline);

                timeline.preview_drop_asset = new_preview_drop_asset;
                timeline.interaction.snap_guide = new_snap_guide;
                cx.notify();
            });
        }
        AppEvent::DragDrop => {
            editor.update(cx, |editor, cx| -> Result<()> {
                editor.active_asset_drag = AssetBeingDragged::None;
                cx.notify();
                let Some(timeline) = editor.timeline.as_mut() else {
                    return Ok(());
                };
                timeline.interaction.snap_guide = None;
                let Some(drop_preview) = timeline.preview_drop_asset.take() else {
                    return Ok(());
                };

                if drop_preview
                    .validate_placement(&timeline.editing_state)
                    .is_err()
                {
                    return Ok(());
                }

                let (placement_track, preview) = match drop_preview {
                    DropPreview::ExistingTrack(preview) => {
                        (PlacementTrack::Existing(preview.track_id), preview)
                    }
                    DropPreview::NewTrack { track, preview } => {
                        (PlacementTrack::New(track), preview)
                    }
                };

                match preview.asset {
                    AssetBeingDragged::Srt(srt) => {
                        let mut text_clips =
                            srt_text_clips(&srt.srt, timeline.editing_state.settings.frame_rate);
                        for clip in &mut text_clips {
                            clip.track_id = preview.track_id;
                            clip.timeline_start += preview.start_time;
                        }
                        let clips = text_clips.into_iter().map(Clip::Text).collect::<Vec<_>>();

                        let selected_clip_ids = clips.iter().map(Clip::id).collect::<HashSet<_>>();
                        let selected_clip_id = clips.first().map(Clip::id);
                        let should_save = edit_timeline(
                            timeline,
                            add_clips_action(placement_track, clips, Vec::new()),
                        )?;
                        timeline.interaction.selected_clip_ids = selected_clip_ids;
                        timeline.interaction.selected_clip_id = selected_clip_id;
                        if should_save {
                            timeline.save()?;
                            match editor.preview.target {
                                PreviewTarget::Timeline { .. } => {
                                    editor.preview.target = timeline_preview_target(
                                        timeline,
                                        &editor.project_root,
                                        cx,
                                    )?;
                                }
                                _ => {
                                    // do nothing
                                }
                            }
                        }
                    }
                    AssetBeingDragged::Media(asset) => {
                        if !matches!(asset.metadata.kind(), MediaKind::Video | MediaKind::Audio) {
                            return Ok(());
                        }
                        editor.place_explorer_asset(
                            asset.absolute_path.clone(),
                            placement_track,
                            preview.start_time,
                            asset.metadata,
                            cx,
                        )?;
                    }
                    AssetBeingDragged::None => return Ok(()),
                }
                cx.notify();
                Ok(())
            })?;
        }
        AppEvent::TimelineSeek { frame_index } => {
            editor.update(cx, |editor, cx| -> Result<()> {
                let Some(timeline) = editor.timeline.as_ref() else {
                    return Err(anyhow!("TimelineSeek arrived while no timeline is open"));
                };
                if timeline.has_offline_clips() {
                    editor.preview.target = PreviewTarget::None;
                    cx.notify();
                    return Ok(());
                }
                match &editor.preview.target {
                    PreviewTarget::Timeline { player, .. } => {
                        player.update(cx, |player, cx| {
                            let position =
                                player.backend().timeline().position_at_frame(frame_index);
                            let result = player.seek(position);
                            cx.notify();
                            result
                        })?;
                    }
                    _ => {
                        let relative_path = match timeline.path.strip_prefix(&editor.project_root) {
                            Ok(relative_path) => relative_path.to_path_buf(),
                            Err(_) => timeline.path.clone(),
                        };
                        let timeline_directory = timeline
                            .path
                            .parent()
                            .context("Timeline path has no parent directory")?; // 素材路径相对于时间线文件所在目录。
                        let mut timeline_player = TimelinePlayer::from_editing_state(
                            timeline.editing_state.clone(),
                            timeline_directory,
                        )?;
                        timeline_player.title = timeline
                            .path
                            .file_name()
                            .context("Timeline path has no file name")?
                            .to_string_lossy()
                            .into_owned();
                        let position = timeline_player
                            .backend()
                            .timeline()
                            .position_at_frame(frame_index);
                        timeline_player.backend_mut().seek(position)?;
                        let player = cx.new(move |_| timeline_player);
                        editor.preview.target = PreviewTarget::Timeline {
                            _task: player.update(cx, |player, cx| player.start(cx)),
                            _subscription: cx.observe(&player, |_, _, cx| cx.notify()),
                            path: relative_path,
                            player,
                        };
                    }
                }
                Ok(())
            })?;
        }
        AppEvent::OpenTimeline { path } => {
            editor.update(cx, |editor, cx| -> Result<()> {
                if let Err(error) = editor.open_timeline(path.clone(), cx) {
                    log::error!("Could not open timeline: {error:?}");
                    editor.preview.target = PreviewTarget::Error {
                        path,
                        error: format!("{error:?}"),
                    };
                }
                cx.notify();
                Ok(())
            })?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub(crate) struct AssetDragMoveEvent {
    pub(crate) event: MouseMoveEvent,
    pub(crate) bounds: Bounds<Pixels>,
}

impl EventEmitter<AppEvent> for EventBus {}

enum PlacementTrack {
    Existing(Ulid),
    New(Track),
}

// Private APIs only
impl Editor {
    fn place_explorer_asset(
        &mut self,
        media_path: PathBuf,
        placement_track: PlacementTrack,
        start: TimelineFrameIndex,
        mut asset: Asset,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(timeline) = self.timeline.as_ref() else {
            return Ok(());
        };
        let duration = timeline
            .editing_state
            .nearest_time(asset.duration().unwrap_or(0.0))
            .max(TimelineFrameIndex::ONE_FRAME);
        let (track_id, track_kind) = match &placement_track {
            PlacementTrack::Existing(track_id) => {
                validate_clip_placement(
                    &timeline.editing_state,
                    *track_id,
                    asset.kind(),
                    duration,
                    start,
                    &HashSet::new(),
                )?;
                let track = timeline
                    .editing_state
                    .track(*track_id)
                    .context("The drop target track no longer exists")?;
                (track.id, track.kind)
            }
            PlacementTrack::New(track) => (track.id, track.kind),
        };

        let Some(timeline) = self.timeline.as_mut() else {
            return Ok(());
        };
        let timeline_directory = timeline
            .path
            .parent()
            .context("Timeline path has no parent directory")?;
        let asset_path = relative_asset_path(timeline_directory, &media_path); // 素材路径相对于时间线文件所在目录。
        let (asset_id, assets) = if let Some(asset_id) = timeline
            .editing_state
            .assets
            .iter()
            .find(|existing| existing.path() == &asset_path)
            .map(|existing| existing.id())
        {
            (asset_id, Vec::new())
        } else {
            asset.set_id(Ulid::generate());
            asset.set_path(asset_path);
            let asset_id = asset.id();
            (asset_id, vec![asset])
        };
        let clip_id = Ulid::generate();
        let media_clip = match track_kind {
            TrackKind::Video => Clip::Video(VideoClip::new(
                clip_id,
                track_id,
                asset_id,
                start,
                TimelineFrameIndex::ZERO,
                duration,
                VideoClipProperties::default(),
                AudioClipProperties::default(),
            )),
            TrackKind::Audio => Clip::Audio(timeline::AudioClip::new(
                clip_id,
                track_id,
                asset_id,
                start,
                TimelineFrameIndex::ZERO,
                duration,
                AudioClipProperties::default(),
            )),
            TrackKind::Text => bail!("the drop target is not a media track"),
        };

        let should_save = edit_timeline(
            timeline,
            add_clips_action(placement_track, vec![media_clip], assets),
        )?;

        self.explorer.selected_file = media_path
            .strip_prefix(&self.project_root)
            .ok()
            .map(Path::to_path_buf); // Explorer 的选中项仍相对于项目根目录。
        self.select_only_clip(Some(clip_id));
        let Some(timeline) = self.timeline.as_ref() else {
            return Ok(());
        };
        if should_save {
            timeline.save()?;
            match self.preview.target {
                PreviewTarget::Timeline { .. } => {
                    self.preview.target =
                        timeline_preview_target(timeline, &self.project_root, cx)?;
                }
                _ => {
                    // do nothing
                }
            }
        }

        self.schedule_active_timeline_waveforms(cx);
        Ok(())
    }
}

fn add_clips_action(
    placement_track: PlacementTrack,
    clips: Vec<Clip>,
    assets: Vec<Asset>,
) -> EditAction {
    match placement_track {
        PlacementTrack::Existing(_) => EditAction::AddClips { clips, assets },
        PlacementTrack::New(track) => EditAction::AddClipsOnNewTrack {
            track,
            clips,
            assets,
        },
    }
}

fn handle_app_event_edit(
    editor: &Entity<Editor>,
    edit_action: EditAction,
    cx: &mut AsyncApp,
) -> Result<()> {
    editor.update(cx, |editor, cx| -> Result<()> {
        let Some(timeline) = editor.timeline.as_mut() else {
            return Ok(());
        };
        // 播放和 preview 内的 seek 只移动 player；
        // edit 前把 timeline 的 playhead 同步到 player 的 frame_index。
        match &editor.preview.target {
            PreviewTarget::Timeline { path, player, .. }
                if editor.project_root.join(path) == timeline.path =>
            {
                timeline.set_playhead(player.read(cx).backend().frame_index());
            }
            _ => {
                // do nothing
            }
        }
        let track_lock_changed = matches!(edit_action, EditAction::ToggleTrackLock { .. });
        let timeline_replaced = matches!(edit_action, EditAction::ReplaceTimeline { .. });
        let mute_change = match &edit_action {
            EditAction::SetClipMuted { clip_id, muted } => Some((*clip_id, *muted)),
            _ => None,
        };
        let should_save = edit_timeline(timeline, edit_action)?;
        if should_save {
            timeline.save()?;
        }
        if should_save || timeline_replaced {
            // 预览播放器持有编辑前的快照；编辑提交后按新状态重建。
            // 有 offline clip 时 preview 是 None；relink 之后要重建回 timeline。
            match editor.preview.target {
                PreviewTarget::Timeline {
                    ref player,
                    ref path,
                    ..
                } if mute_change.is_some() && editor.project_root.join(path) == timeline.path => {
                    let (clip_id, muted) = mute_change.expect("mute change was checked");
                    player.update(cx, |player, cx| {
                        let result = player.set_clip_muted(clip_id, muted);
                        cx.notify();
                        result
                    })?;
                }
                PreviewTarget::Timeline { .. } | PreviewTarget::None if !track_lock_changed => {
                    editor.preview.target =
                        timeline_preview_target(timeline, &editor.project_root, cx)?;
                }
                _ => {
                    // do nothing
                }
            }
        }
        editor.property_panel = current_property_panel(editor);
        match (&editor.missing_media_dialog, editor.timeline.as_ref()) {
            (Some(_), Some(timeline)) => {
                let dialog = missing_media_dialog(timeline);
                editor.missing_media_dialog = match dialog.files.is_empty() {
                    true => None,
                    false => Some(dialog),
                };
            }
            _ => {
                // do nothing
            }
        }
        cx.notify();
        Ok(())
    })
}

async fn generate_waveforms(editor: &Entity<Editor>, paths: Vec<PathBuf>, cx: &mut AsyncApp) {
    // 跳过已缓存或正在生成的素材，其余记为生成中。
    let new_paths = editor.update(cx, |editor, _| {
        let mut new_paths = paths
            .into_iter()
            .filter(|path| {
                !editor.waveform_cache.contains_key(path) && !editor.waveform_jobs.contains(path)
            })
            .collect::<Vec<_>>();
        new_paths.sort();
        new_paths.dedup();
        editor.waveform_jobs.extend(new_paths.iter().cloned());
        new_paths
    });
    for media_path in new_paths {
        let source = media_path.clone();
        let result = cx
            .background_executor()
            .spawn(async move { generate_waveform(&source) })
            .await;
        editor.update(cx, |editor, cx| {
            editor.waveform_jobs.remove(&media_path);
            match result {
                Ok(waveform) => {
                    editor.waveform_cache.insert(media_path, Arc::new(waveform));
                }
                Err(error) => log::error!("Waveform: {error:?}"),
            }
            cx.notify();
        });
    }
}

fn timeline_waveform_paths(
    timeline: &TimelineEditingState,
    timeline_directory: &Path,
) -> Vec<PathBuf> {
    let referenced_assets = timeline
        .clips
        .iter()
        .filter_map(|clip| clip.asset_id())
        .collect::<HashSet<_>>();
    timeline
        .assets
        .iter()
        .filter(|asset| asset.has_audio() && referenced_assets.contains(&asset.id()))
        .map(|asset| resolve_asset_path(timeline_directory, asset.path()))
        .collect()
}
