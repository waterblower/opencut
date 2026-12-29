---
name: opencut
description: Edit the OpenCut video timelines (*.timeline, *.timeline.json) in this project with the OpenCut command line tool. Use when the user asks to cut, trim, move, add or remove clips, edit subtitles or tracks, close gaps, or export a video, and when you need the timeline file format.
---

# OpenCut timelines

This folder is an OpenCut video project. Each `*.timeline` or `*.timeline.json` file is one
edit, stored as JSON. The OpenCut command line tool is:

```sh
"{{OPENCUT_CLI}}" --help
```

Run it with that full path; it is not on `PATH`. Below, `opencut` stands for that path.

## Commands

| Task | Command |
| --- | --- |
| Get the JSON Schema of timeline files | `opencut schema` |
| Check a timeline and the media it uses | `opencut validate <timeline>` |
| Read a media file's duration, size and codecs | `opencut probe <absolute media path>` |
| Close the gaps where no track has a clip | `opencut timeline remove-gaps <timeline> --write-inplace` |
| Keep only the parts covered by subtitles | `opencut timeline keep-text-sections <timeline> --write-inplace` |
| Export an MP4 | `opencut export <timeline> -o <output.mp4>` |

Run `opencut <command> --help` for the other options.

## Editing a timeline

1. Use a command above when one does the whole edit.
2. Otherwise run `opencut schema`, read the timeline file, and edit its JSON.
3. Run `opencut validate <timeline>` after every edit and fix what it reports.

When the timeline is open in OpenCut, the editor loads each write as one undo step. Make all
the changes for one request in a single write. Read the file again before each edit, because
the editor also saves to it.

The schema does not say that:

- `timeline_start`, `source_in` and `source_out` are frame numbers at the timeline's
  `frame_rate`, not the media's. `source_out` is exclusive.
- Clips on the same track must not overlap.
- Earlier tracks are drawn above later tracks.
- A new track needs `"visible": true`; the default is hidden.
- Every `id` is a ULID and must be unique. Keep the ids of existing items.
- Asset paths are relative to the timeline file's folder.
- `view_state` is the editor's scroll and zoom. Leave it unchanged.

Never modify the source media files.
Don't export by default.
