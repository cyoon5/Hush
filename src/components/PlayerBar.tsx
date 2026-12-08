import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from "react";
import { api, type Repeat } from "../lib/api";
import { run, useStore } from "../lib/store";
import { formatTime } from "../lib/tracks";
import { Artwork } from "./Artwork";
import { Icon } from "./Icon";

const NEXT_REPEAT: Record<Repeat, Repeat> = { off: "all", all: "one", one: "off" };
const REPEAT_LABEL: Record<Repeat, string> = {
  off: "Repeat: off",
  all: "Repeat: all songs",
  one: "Repeat: this song",
};

/** How full a slider is, for its CSS. */
function fill(value: number, max: number): CSSProperties {
  return { "--fill": `${max > 0 ? Math.min(100, (value / max) * 100) : 0}%` } as CSSProperties;
}

/** Where the bar is: the player's last report, moved forward by the time since while playing. */
interface Clock {
  ms: number;
  at: number;
  playing: boolean;
}

function clockNow(clock: Clock): number {
  // Never runs far ahead if a report is late.
  return clock.playing ? clock.ms + Math.min(performance.now() - clock.at, 1000) : clock.ms;
}

/** Differences smaller than this are eased in instead of jumping. */
const EASE_WITHIN_MS = 750;
/** After a seek, reports this far from the new spot are from before it, and are ignored. */
const STALE_AFTER_SEEK_MS = 1500;

/**
 * The seek bar. The player reports the position 4 times a second, and the bar moves every
 * frame in between. It updates the page directly instead of through React, so it stays smooth
 * without redrawing the player bar 60 times a second.
 *
 * Hush draws this slider itself. The browser's slider got confused by the position changing
 * every frame, so clicks sometimes did nothing or went to the previous spot.
 */
function SeekBar({
  durationMs,
  disabled,
  playing,
}: {
  durationMs: number;
  disabled: boolean;
  playing: boolean;
}) {
  const positionMs = useStore((s) => s.positionMs);
  const clock = useRef<Clock>({ ms: positionMs, at: performance.now(), playing });
  const seekTarget = useRef<{ ms: number; until: number } | null>(null);
  // While dragging, the bar shows where the pointer is. It seeks only when released.
  const chosen = useRef<number | null>(null);
  const [dragging, setDragging] = useState(false);
  const length = useRef(durationMs);
  length.current = durationMs;
  const slider = useRef<HTMLDivElement>(null);
  const elapsed = useRef<HTMLSpanElement>(null);

  const shownMs = () => Math.min(chosen.current ?? clockNow(clock.current), length.current);

  function draw() {
    const ms = shownMs();
    const total = length.current;
    const fillText = `${total > 0 ? Math.min(100, (ms / total) * 100) : 0}%`;
    const time = formatTime(ms);
    if (slider.current) {
      slider.current.style.setProperty("--fill", fillText);
      slider.current.setAttribute("aria-valuenow", String(Math.round(ms / 1000)));
      slider.current.setAttribute("aria-valuetext", `${time} of ${formatTime(total)}`);
    }
    if (elapsed.current && elapsed.current.textContent !== time) {
      elapsed.current.textContent = time;
    }
  }

  // A report from the player.
  useEffect(() => {
    const target = seekTarget.current;
    if (target) {
      if (Math.abs(positionMs - target.ms) > STALE_AFTER_SEEK_MS && performance.now() < target.until) {
        return;
      }
      seekTarget.current = null;
    }
    const current = clock.current;
    const shown = clockNow(current);
    const difference = positionMs - shown;
    const ms =
      current.playing && Math.abs(difference) < EASE_WITHIN_MS
        ? shown + difference * 0.2
        : positionMs;
    clock.current = { ms, at: performance.now(), playing: current.playing };
    draw();
  }, [positionMs]);

  // Playing or pausing keeps the bar where it is, then moves it every frame while playing.
  useEffect(() => {
    clock.current = { ms: clockNow(clock.current), at: performance.now(), playing };
    draw();
    if (!playing) return;
    let frame = requestAnimationFrame(function tick() {
      draw();
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [playing, durationMs]);

  function at(event: PointerEvent<HTMLDivElement>): number {
    const box = event.currentTarget.getBoundingClientRect();
    const fraction = box.width > 0 ? (event.clientX - box.left) / box.width : 0;
    return Math.min(1, Math.max(0, fraction)) * durationMs;
  }

  function preview(position: number) {
    chosen.current = position;
    setDragging(true);
    draw();
  }

  function commit(position: number) {
    chosen.current = null;
    setDragging(false);
    const now = performance.now();
    seekTarget.current = { ms: position, until: now + 2000 };
    clock.current = { ms: position, at: now, playing: clock.current.playing };
    draw();
    void run(() => api.seek(position));
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.ctrlKey || event.shiftKey || event.altKey) return;
    const step = { ArrowRight: 5000, ArrowUp: 5000, ArrowLeft: -5000, ArrowDown: -5000 }[
      event.key
    ];
    let position: number | undefined;
    if (step !== undefined) position = shownMs() + step;
    else if (event.key === "Home") position = 0;
    else if (event.key === "End") position = durationMs;
    if (position === undefined) return;
    event.preventDefault();
    commit(Math.min(durationMs, Math.max(0, position)));
  }

  return (
    <div className="seek">
      <span ref={elapsed} />
      <div
        ref={slider}
        className={`slider${dragging ? " dragging" : ""}`}
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label="Position"
        aria-valuemin={0}
        aria-valuemax={Math.round(durationMs / 1000)}
        aria-disabled={disabled}
        onPointerDown={(event) => {
          if (disabled || event.button !== 0) return;
          // Keeps receiving the pointer even if it leaves the bar while dragging.
          event.currentTarget.setPointerCapture(event.pointerId);
          preview(at(event));
        }}
        onPointerMove={(event) => {
          if (event.currentTarget.hasPointerCapture(event.pointerId)) preview(at(event));
        }}
        onPointerUp={(event) => {
          if (chosen.current !== null) commit(at(event));
        }}
        onLostPointerCapture={() => {
          if (chosen.current !== null) commit(chosen.current);
        }}
        onKeyDown={onKeyDown}
      >
        <div className="slider-track" />
        <div className="slider-thumb" />
      </div>
      <span>{formatTime(durationMs)}</span>
    </div>
  );
}

function Volume({ volume }: { volume: number }) {
  // The volume to restore after unmuting.
  const [beforeMute, setBeforeMute] = useState(0.8);
  const muted = volume === 0;

  function toggleMute() {
    if (!muted) setBeforeMute(volume);
    void run(() => api.setVolume(muted ? beforeMute : 0));
  }

  return (
    <div className="volume">
      <button
        type="button"
        className="icon-button"
        aria-label="Mute"
        aria-pressed={muted}
        onClick={toggleMute}
      >
        <Icon name={muted ? "muted" : "volume"} />
      </button>
      <input
        type="range"
        aria-label="Volume"
        min={0}
        max={100}
        value={Math.round(volume * 100)}
        style={fill(volume, 1)}
        onChange={(e) => {
          const next = Number(e.target.value) / 100;
          // Update the slider right away so it doesn't lag.
          useStore.setState((s) => ({ player: s.player && { ...s.player, volume: next } }));
          void run(() => api.setVolume(next));
        }}
      />
    </div>
  );
}

export function PlayerBar() {
  const player = useStore((s) => s.player);
  const track = useStore((s) =>
    s.player?.trackId ? s.trackById.get(s.player.trackId) : undefined,
  );
  const playing = player?.playing ?? false;
  const repeat = player?.repeat ?? "off";
  const shuffle = player?.shuffle ?? false;

  return (
    <footer className="player" aria-label="Player">
      <div className="now-playing">
        <Artwork trackId={track?.id ?? null} />
        <div className="track-text">
          <div className="track-title" title={track?.title}>
            {track?.title ?? "Nothing playing"}
          </div>
          <div className="track-artist">{track && (track.artist || "Unknown artist")}</div>
        </div>
      </div>
      <div className="transport">
        <div className="transport-buttons">
          <button
            type="button"
            className="icon-button"
            aria-label="Shuffle"
            title="Shuffle"
            aria-pressed={shuffle}
            onClick={() => void run(() => api.setShuffle(!shuffle))}
          >
            <Icon name="shuffle" />
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="Previous"
            title="Previous (Ctrl+Left)"
            disabled={!track}
            onClick={() => void run(api.previous)}
          >
            <Icon name="previous" />
          </button>
          <button
            type="button"
            className="play-button"
            aria-label={playing ? "Pause" : "Play"}
            title={playing ? "Pause (Space)" : "Play (Space)"}
            disabled={!track}
            onClick={() => void run(api.togglePlay)}
          >
            <Icon name={playing ? "pause" : "play"} />
          </button>
          <button
            type="button"
            className="icon-button"
            aria-label="Next"
            title="Next (Ctrl+Right)"
            disabled={!track}
            onClick={() => void run(api.next)}
          >
            <Icon name="next" />
          </button>
          <button
            type="button"
            className="icon-button repeat"
            aria-label={REPEAT_LABEL[repeat]}
            title={REPEAT_LABEL[repeat]}
            data-active={repeat !== "off"}
            onClick={() => void run(() => api.setRepeat(NEXT_REPEAT[repeat]))}
          >
            <Icon name="repeat" />
            {repeat === "one" && <span className="repeat-one">1</span>}
          </button>
        </div>
        {/* A new key clears any unfinished drag when the song changes. */}
        <SeekBar
          key={track?.id}
          durationMs={track?.durationMs ?? 0}
          disabled={!track}
          playing={playing}
        />
      </div>
      <Volume volume={player?.volume ?? 0.8} />
    </footer>
  );
}
