import { api } from "./api";
import { run, useStore } from "./store";

const VOLUME_STEP = 0.05;
const SEEK_STEP_MS = 10_000;

function focusInput(id: string): boolean {
  const input = document.getElementById(id);
  if (!(input instanceof HTMLInputElement)) return false;
  input.focus();
  input.select();
  return true;
}

function changeVolume(change: number) {
  const { player } = useStore.getState();
  if (!player) return;
  const volume = Math.min(1, Math.max(0, player.volume + change));
  // Update now so that holding the key keeps changing the volume.
  useStore.setState({ player: { ...player, volume } });
  void run(() => api.setVolume(volume));
}

/** Boxes where you type text, which need Space and the arrow keys. */
const TEXT_FIELDS =
  'input:not([type="range"]):not([type="checkbox"]):not([type="radio"]), textarea, select, [contenteditable="true"]';

function isTyping(event: KeyboardEvent): boolean {
  return event.target instanceof Element && !!event.target.closest(TEXT_FIELDS);
}

function isPlainSpace(event: KeyboardEvent): boolean {
  return event.key === " " && !event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey;
}

/**
 * Buttons react to Space when it is released. Blocking that too means Space never presses the
 * last button clicked, such as Next, even after switching to another app and back.
 */
export function handleShortcutKeyUp(event: KeyboardEvent) {
  const { modal, menu } = useStore.getState();
  if (isPlainSpace(event) && !modal && !menu && !isTyping(event)) event.preventDefault();
}

/** Handles keyboard shortcuts unless another control needs the key. */
export function handleShortcut(event: KeyboardEvent) {
  const { modal, menu } = useStore.getState();
  if (event.defaultPrevented || event.altKey || event.metaKey || modal || menu) return;

  if (event.ctrlKey && !event.shiftKey) {
    const key = event.key.toLowerCase();
    if (key === "f" || key === "l") {
      // Always block WebView2's own find bar, even on pages without a search box.
      event.preventDefault();
      focusInput(key === "f" ? "search-input" : "link-input");
      return;
    }
  }

  // Typing uses Space and the arrow keys.
  if (isTyping(event)) return;
  const target = event.target instanceof Element ? event.target : null;

  let action: (() => void) | undefined;
  if (event.ctrlKey && !event.shiftKey) {
    action = {
      ArrowRight: () => void run(api.next),
      ArrowLeft: () => void run(api.previous),
      ArrowUp: () => changeVolume(VOLUME_STEP),
      ArrowDown: () => changeVolume(-VOLUME_STEP),
    }[event.key];
    // Holding the key shouldn't skip through the whole queue.
    if (event.repeat && event.key.startsWith("Arrow") && !/Up|Down/.test(event.key)) {
      event.preventDefault();
      return;
    }
  } else if (event.shiftKey && !event.ctrlKey) {
    action = {
      ArrowRight: () => void run(() => api.seekBy(SEEK_STEP_MS)),
      ArrowLeft: () => void run(() => api.seekBy(-SEEK_STEP_MS)),
    }[event.key];
  } else if (isPlainSpace(event)) {
    // Always plays or pauses, whichever button or slider was used last. That control loses
    // focus, so it isn't highlighted.
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    action = event.repeat ? () => {} : () => void run(api.togglePlay);
  } else if (!event.ctrlKey && !event.shiftKey && target?.matches('input[type="range"]')) {
    // Sliders use the plain arrow keys.
    return;
  }
  if (action) {
    event.preventDefault();
    action();
  }
}
