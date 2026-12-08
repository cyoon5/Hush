import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api, type LibraryView } from "./api";
import { connect, refreshLibrary, RETRY_DELAYS_MS, useStore } from "./store";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("./api", async (original) => {
  const actual = await original<typeof import("./api")>();
  const api = Object.fromEntries(Object.keys(actual.api).map((name) => [name, vi.fn()]));
  return { ...actual, api };
});

const library: LibraryView = {
  folder: { state: "ready", path: "C:\\Music" },
  tracks: [
    {
      id: "a",
      youtubeId: "v",
      title: "Song",
      artist: "",
      durationMs: 1000,
      filename: "a.mp3",
      size: 1,
      liked: false,
      addedAt: 0,
      missing: false,
    },
  ],
};
const player = {
  trackId: null,
  playing: false,
  positionMs: 0,
  volume: 0.8,
  shuffle: false,
  repeat: "off" as const,
  queue: [],
  index: null,
};
const initial = useStore.getState();
const totalRetryTime = RETRY_DELAYS_MS.reduce((a, b) => a + b, 0);

beforeEach(() => {
  vi.useFakeTimers();
  // The store only needs these parts of the browser.
  vi.stubGlobal("document", { hidden: false, addEventListener: vi.fn(), removeEventListener: vi.fn() });
  vi.stubGlobal("window", { addEventListener: vi.fn(), removeEventListener: vi.fn() });
  useStore.setState(initial, true);
  vi.mocked(listen).mockResolvedValue(() => {});
  vi.mocked(api.getLibrary).mockResolvedValue(library);
  vi.mocked(api.getPlayer).mockResolvedValue(player);
  vi.mocked(api.getPlaylists).mockResolvedValue([]);
  vi.mocked(api.getDownloads).mockResolvedValue([]);
  vi.mocked(api.setUiVisible).mockResolvedValue();
  vi.mocked(api.logUiError).mockResolvedValue();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

test("songs load even if listening for updates fails", async () => {
  vi.mocked(listen).mockRejectedValue(new Error("not ready"));
  const stop = connect();
  await vi.advanceTimersByTimeAsync(0);
  expect(useStore.getState().tracks).toHaveLength(1);
  // The UI keeps trying to listen, and reports the problem only at the end.
  await vi.advanceTimersByTimeAsync(totalRetryTime);
  expect(useStore.getState().toasts.map((t) => t.message)).toContain("not ready");
  stop();
});

test("loading retries while Hush is still starting", async () => {
  vi.mocked(api.getLibrary)
    .mockRejectedValueOnce("state not managed")
    .mockRejectedValueOnce("state not managed")
    .mockResolvedValue(library);
  vi.mocked(api.getPlayer).mockRejectedValueOnce("state not managed").mockResolvedValue(player);
  const stop = connect();
  await vi.advanceTimersByTimeAsync(totalRetryTime);
  const state = useStore.getState();
  expect(state.tracks).toHaveLength(1);
  expect(state.player).toEqual(player);
  // Errors that were fixed by retrying aren't shown.
  expect(state.toasts).toEqual([]);
  expect(state.loadError).toBeNull();
  stop();
});

test("a library that never loads says so instead of looking empty", async () => {
  vi.mocked(api.getLibrary).mockRejectedValue("The database is locked.");
  const stop = connect();
  await vi.advanceTimersByTimeAsync(totalRetryTime);
  expect(useStore.getState().loaded).toBe(false);
  expect(useStore.getState().loadError).toBe("The database is locked.");
  expect(api.logUiError).toHaveBeenCalledWith("The database is locked.");

  // "Try again" works once the problem is gone.
  vi.mocked(api.getLibrary).mockResolvedValue(library);
  await refreshLibrary();
  expect(useStore.getState().loadError).toBeNull();
  expect(useStore.getState().tracks).toHaveLength(1);
  stop();
});
