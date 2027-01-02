import {
  ClipSubtitle,
  Divider,
  FadeSection,
  Field,
  PanelCard,
  PanelHeader,
  SectionLabel,
  TimingCell,
} from "../components/panel.tsx";
import { AudioClip, TextClip, VideoClip } from "../components/timeline-clip.tsx";
import { INTERVIEW_A_WIDE, MUSIC_BED } from "../components/waveform-samples.ts";
import type { PanelTrackKind } from "../components/panel.tsx";
import type { Child, Markup } from "@design/jsx/jsx-runtime";

export default function ClipFadesPage(): Markup {
  return (
    <main class="w-[1336px] bg-sheet px-12 pt-9 pb-[60px] font-sans text-ink">
      <h1 class="text-2xl leading-8 font-bold">Clip Fades</h1>
      <p class="mt-2 text-sm leading-5 text-dim">
        Each clip has a fade in and a fade out, set in seconds in the property panel. Both default to 0, no fade.
      </p>

      <Section
        title="Property panel"
        caption="A FADE section follows TIMING in all three clip panels. The sections below it are unchanged and cropped here."
      >
        <div class="grid grid-cols-[280px_280px_280px_280px] gap-x-10">
          <Variant label="Video clip" note="One pair of values fades picture and sound together.">
            <ClipPanel kind="V" />
          </Variant>
          <Variant label="Audio clip" note="Fades the sound between silence and the clip's gain.">
            <ClipPanel kind="A" />
          </Variant>
          <Variant label="Text clip" note="Fades the text and its background together. CONTENT, above TIMING, is not shown.">
            <ClipPanel kind="T" />
          </Variant>
          <Variant label="Locked track · read-only" note="Same layout, without editable fields.">
            <ClipPanel kind="V" locked />
          </Variant>
        </div>
      </Section>

      <Section title="Fade fields" caption="Typing a number updates the clip and the preview.">
        <div class="grid grid-cols-[280px_280px_280px_280px] gap-x-10">
          <Variant label="No fade" note="The default for new and existing clips.">
            <FadeCard fadeIn="0.00" fadeOut="0.00" />
          </Variant>
          <Variant label="Editing" note="Amber border, as in other focused fields.">
            <FadeCard fadeIn="1.5" fadeOut="0.00" focused="in" />
          </Variant>
          <Variant
            label="At the limit"
            note="On a 4-second clip, a 3-second fade in leaves at most 1 second for the fade out. Larger values stop there."
          >
            <FadeCard fadeIn="3.00" fadeOut="1.00" />
          </Variant>
        </div>
      </Section>

      <Section
        title="Timeline clips"
        caption="A diagonal marks the length of each fade, and the faded part above it is darkened. It is display only: it can't be dragged."
      >
        <div class="grid grid-cols-[348px_348px_348px] gap-x-10 gap-y-8">
          <Variant label="No fade">
            <VideoClip width={348} name="interview-a.mov" waveform={INTERVIEW_A_WIDE} />
          </Variant>
          <Variant label="Fade in">
            <VideoClip width={348} name="interview-a.mov" waveform={INTERVIEW_A_WIDE} fade={{ in: 56 }} />
          </Variant>
          <Variant label="Fade in and out · selected">
            <VideoClip width={348} name="interview-a.mov" waveform={INTERVIEW_A_WIDE} fade={{ in: 56, out: 84 }} selected />
          </Variant>
          <Variant label="Audio clip">
            <AudioClip width={348} name="music-bed.m4a" waveform={MUSIC_BED} fade={{ in: 56, out: 84 }} />
          </Variant>
          <Variant label="Text clip">
            <TextClip width={160} name="Let's get started" fade={{ in: 20, out: 20 }} />
          </Variant>
          <Variant label="Locked track">
            <VideoClip width={348} name="interview-a.mov" waveform={INTERVIEW_A_WIDE} fade={{ in: 56, out: 84 }} locked />
          </Variant>
        </div>
      </Section>
    </main>
  );
}

function Section(props: { title: string; caption: string; children: Child }): Markup {
  return (
    <section class="mt-9 border-t border-rule pt-7">
      <h2 class="text-lg leading-6 font-semibold">{props.title}</h2>
      <p class="mt-1 text-sm leading-5 text-dim">{props.caption}</p>
      <div class="mt-6">{props.children}</div>
    </section>
  );
}

function Variant(props: { label: string; note?: string; children: Child }): Markup {
  return (
    <div>
      <p class="text-[13px] leading-4 font-semibold">{props.label}</p>
      <div class="mt-3">{props.children}</div>
      {props.note === undefined ? null : <p class="mt-5 text-[13px] leading-[18px] text-dim">{props.note}</p>}
    </div>
  );
}

const CLIP: Record<PanelTrackKind, { type: string; track: string; title: string; next: string }> = {
  V: { type: "Video clip", track: "Video 1", title: "broll-street.mov", next: "TRANSFORM" },
  A: { type: "Audio clip", track: "Audio 1", title: "voice-over.m4a", next: "AUDIO" },
  T: { type: "Text clip", track: "Text 1", title: "Let's get started", next: "STYLE" },
};

/// The top of a clip panel, from the header to the heading of the section after FADE.
function ClipPanel(props: { kind: PanelTrackKind; locked?: boolean }): Markup {
  const { kind, locked } = props;
  const clip = CLIP[kind];
  return (
    <PanelCard height={kind === "T" ? 302 : 362} locked={locked}>
      <PanelHeader
        locked={locked}
        icon={locked ? { type: "locked" } : { type: "track", kind }}
        title={clip.title}
        subtitle={<ClipSubtitle clipType={clip.type} track={clip.track} kind={kind} locked={locked} />}
        bottomDivider
      />
      <div class="px-4 pt-[14.5px]">
        {kind === "T" ? <TextTiming /> : <MediaTiming locked={locked} />}
        <Divider class="mt-4" />
        <FadeSection class="mt-[13.5px]" fadeIn="1.00" fadeOut="1.50" locked={locked} />
        <Divider class="mt-4" />
        <SectionLabel class="mt-[13.5px]">{clip.next}</SectionLabel>
      </div>
    </PanelCard>
  );
}

function MediaTiming(props: { locked?: boolean }): Markup {
  return (
    <>
      <SectionLabel>TIMING</SectionLabel>
      <div class="mt-[10.5px] grid grid-cols-2 gap-2">
        <TimingCell name="Start" time="0:08.00" frames="240 f" locked={props.locked} />
        <TimingCell name="Duration" time="0:09.50" frames="285 f" locked={props.locked} />
        <TimingCell name="Source in" time="0:44.00" frames="1320 f" locked={props.locked} />
        <TimingCell name="Source out" time="0:53.50" frames="1605 f" locked={props.locked} />
      </div>
    </>
  );
}

/// The text clip's TIMING section: its duration is editable.
function TextTiming(): Markup {
  return (
    <>
      <SectionLabel>TIMING</SectionLabel>
      <div class="mt-[10.5px] flex gap-2 text-[11px] leading-none text-muted">
        <div>
          <p class="mb-[6px]">Start</p>
          <div class="flex h-[30px] w-[119px] items-center justify-between rounded-md bg-well px-2.5 font-mono">
            <span class="text-[13px] text-text">0:10.03</span>
            <span class="text-dim">303 f</span>
          </div>
        </div>
        <div>
          <p class="mb-[6px]">Duration</p>
          <Field value="4.00" unit="s" width={119} />
        </div>
      </div>
    </>
  );
}

function FadeCard(props: { fadeIn: string; fadeOut: string; focused?: "in" | "out" }): Markup {
  return (
    <PanelCard height={104}>
      <FadeSection class="px-4 pt-[18px]" {...props} />
    </PanelCard>
  );
}
