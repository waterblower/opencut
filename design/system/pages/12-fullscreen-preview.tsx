import { VideoPlayer } from "../components/video-player.tsx";
import type { Markup } from "@design/jsx/jsx-runtime";

export default function FullscreenPreviewPage(): Markup {
  return (
    <main class="w-[1536px] bg-sheet px-12 pt-[38px] pb-[60px] font-sans text-ink">
      <h1 class="text-2xl leading-8 font-bold">Fullscreen preview</h1>
      <p class="mt-2 text-sm leading-5 text-dim">
        The player covers the whole screen, with no title bar, menu bar or Dock. The button, Esc or F exits and restores
        the window.
      </p>
      <div class="mt-8">
        <VideoPlayer
          width={1440}
          screenHeight={900}
          icon="pause"
          progress={938.7}
          caption="Let's get started"
          time="0:12"
          total="0:18"
          file="devlog 7.timeline"
        />
      </div>
    </main>
  );
}
