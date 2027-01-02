import { COLOR } from "../theme.ts";
import type { Child, Markup } from "@design/jsx/jsx-runtime";

import type { Waveform } from "./waveform-samples.ts";

const CLIP = {
  text: { fill: "bg-[#7251a3]", border: "border-[#8261b3]" },
  video: { fill: "bg-[#294d75]", border: "border-[#395d85]" },
  audio: { fill: "bg-[#24656b]", border: "border-[#34757b]" },
} as const;

/// Fade lengths in px at the timeline's zoom.
export type Fade = { in?: number; out?: number };

/// A 64px clip body with a 1px border. Children are placed from the clip's outer edge;
/// `absolute` offsets in CSS start inside the border, hence the 1px less in each label.
function ClipFrame(props: {
  kind: keyof typeof CLIP;
  width: number;
  selected?: boolean;
  locked?: boolean;
  fade?: Fade;
  children?: Child;
}): Markup {
  const colors = CLIP[props.kind];
  return (
    <div
      class={`relative isolate h-16 overflow-hidden rounded-md border ${colors.fill} ${
        props.selected ? "border-accent" : colors.border
      }`}
      style={`width:${props.width}px`}
    >
      {props.children}
      {props.fade && <ClipFade fade={props.fade} width={props.width} />}
      {props.locked && <div class="hatch-lock-clip absolute inset-0" />}
    </div>
  );
}

/// A diagonal at each faded end, rising from the clip's edge to full strength, with the part
/// that is faded away darkened above it.
function ClipFade(props: { fade: Fade; width: number }): Markup {
  const fadeIn = props.fade.in ?? 0;
  const fadeOut = props.width - (props.fade.out ?? 0);
  return (
    <svg aria-hidden="true" class="absolute -top-px -left-px" width={props.width} height="64">
      {fadeIn > 0 && (
        <>
          <path d={`M0 64V0H${fadeIn}Z`} fill="#000" fill-opacity="0.4" />
          <path d={`M0 64L${fadeIn} 0`} stroke={COLOR.text} stroke-opacity="0.8" stroke-width="1.5" />
        </>
      )}
      {fadeOut < props.width && (
        <>
          <path d={`M${props.width} 64V0H${fadeOut}Z`} fill="#000" fill-opacity="0.4" />
          <path d={`M${props.width} 64L${fadeOut} 0`} stroke={COLOR.text} stroke-opacity="0.8" stroke-width="1.5" />
        </>
      )}
    </svg>
  );
}

/// The clip name, 12px semibold, with its baseline 20px (top) or 52px (bottom) below the clip's top.
function ClipName(props: { name: string; bottom?: boolean }): Markup {
  // SF Pro's baseline sits 0.8605 × font size below the top of a `leading-none` box.
  const top = (props.bottom ? 52 : 20) - 12 * 0.8605 - 1;
  return (
    <span
      class="absolute left-[7px] z-10 text-xs leading-none font-semibold whitespace-nowrap text-text"
      style={`top:${top}px`}
    >
      {props.name}
    </span>
  );
}

function ClipWaveform(props: { waveform: Waveform; width: number }): Markup {
  const { waveform } = props;
  return (
    <svg
      aria-hidden="true"
      class="absolute -top-px -left-px"
      width={waveform.width}
      height="64"
      viewBox={`0 0 ${waveform.width} 64`}
    >
      <path d={waveform.d} stroke="#69c5cf" stroke-opacity="0.82" stroke-width="2" fill="none" />
    </svg>
  );
}

export function TextClip(props: { width: number; name: string; selected?: boolean; fade?: Fade }): Markup {
  return (
    <ClipFrame kind="text" width={props.width} selected={props.selected} fade={props.fade}>
      <ClipName name={props.name} />
    </ClipFrame>
  );
}

/// A video clip: the waveform of its audio, if it has any, under the name at the bottom.
export function VideoClip(
  props: {
    width: number;
    name: string;
    waveform?: Waveform;
    selected?: boolean;
    locked?: boolean;
    fade?: Fade;
    labelTop?: boolean; // the name at the top instead of the bottom
  },
): Markup {
  return (
    <ClipFrame kind="video" width={props.width} selected={props.selected} locked={props.locked} fade={props.fade}>
      {props.waveform && <ClipWaveform waveform={props.waveform} width={props.width} />}
      <ClipName name={props.name} bottom={!props.labelTop} />
    </ClipFrame>
  );
}

/// An audio clip: the waveform, the name at the top and an "Audio" label at the bottom.
export function AudioClip(
  props: { width: number; name: string; waveform: Waveform; selected?: boolean; fade?: Fade },
): Markup {
  const labelTop = 52 - 12 * 0.8605 - 1;
  return (
    <ClipFrame kind="audio" width={props.width} selected={props.selected} fade={props.fade}>
      <ClipWaveform waveform={props.waveform} width={props.width} />
      <ClipName name={props.name} />
      <span class="absolute left-[7px] z-10 font-mono text-xs leading-none text-[#c8d8e8]" style={`top:${labelTop}px`}>
        Audio
      </span>
    </ClipFrame>
  );
}

/// An existing audio clip seen beside the one being placed, with a plain 11-12px label.
export function NeighborClip(
  props: { width: number; name: string; size: number; left: number; baseline: number },
): Markup {
  return (
    <div
      class="relative h-16 overflow-hidden rounded-md border border-[#34757b] bg-[#24656b]"
      style={`width:${props.width}px`}
    >
      <span
        class="absolute leading-none whitespace-nowrap text-[#c8d8e8]"
        style={`left:${props.left - 1}px;top:${props.baseline - props.size * 0.8605 - 1}px;font-size:${props.size}px`}
      >
        {props.name}
      </span>
    </div>
  );
}
