import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import {
  api,
  type Job,
  type LibraryFolder,
  type PlayerState,
  type Playlist,
  type PlaylistEntry,
  type Track,
} from "./api";

export type View =
  | { kind: "library" }
  | { kind: "liked" }
  | { kind: "downloads" }
  | { kind: "queue" }
  | { kind: "settings" }
  | { kind: "playlist"; id: string };

export type Modal =
  | { kind: "editTrack"; track: Track }
  | { kind: "deleteTrack"; track: Track }
  | { kind: "addToPlaylist"; track: Track }
  /** Renames `playlist`, or creates a new one and adds `track` to it. */
  | { kind: "playlistName"; playlist?: Playlist; track?: Track }
  | { kind: "deletePlaylist"; playlist: Playlist };

export interface MenuItem {
  label: string;
  danger?: boolean;
  run: () => void;
}

export interface Toast {
  id: number;
  message: string;
  isError: boolean;
}

interface State {
  loaded: boolean;
  /** Set if the library couldn't be loaded, even after retrying. */
  loadError: string | null;
  folder: LibraryFolder | null;
  tracks: Track[];
  trackById: Map<string, Track>;
  playlists: Playlist[];
  /** The open playlist's songs. */
  entries: { playlistId: string; items: PlaylistEntry[] } | null;
  jobs: Job[];
  /** Download percentages by job ID. */
  progress: Record<string, number>;
  player: PlayerState | null;
  /** Separate from `player` because it changes several times per second. */
  positionMs: number;
  view: View;
  modal: Modal | null;
  menu: { x: number; y: number; items: MenuItem[] } | null;
  toasts: Toast[];
}

export const useStore = create<State>()(() => ({
  loaded: false,
  loadError: null,
  folder: null,
  tracks: [],
  trackById: new Map(),
  playlists: [],
  entries: null,
  jobs: [],
  progress: {},
  player: null,
  positionMs: 0,
  view: { kind: "library" },
  modal: null,
  menu: null,
  toasts: [],
}));

const { setState: set, getState: get } = useStore;

let nextToastId = 1;
export function toast(message: string, isError = false) {
  // Don't show the same message twice at once.
  if (get().toasts.some((t) => t.message === message)) return;
  const id = nextToastId++;
  set((s) => ({ toasts: [...s.toasts.slice(-3), { id, message, isError }] }));
  setTimeout(() => dismissToast(id), isError ? 10_000 : 5_000);
}

export function dismissToast(id: number) {
  set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Runs an action and shows any error. Returns whether it succeeded. Quiet runs don't show
 * errors, for attempts that will be retried.
 */
export async function run(
  action: () => Promise<unknown>,
  { quiet = false } = {},
): Promise<boolean> {
  try {
    await action();
    return true;
  } catch (error) {
    if (!quiet) {
      const text = errorText(error);
      toast(text, true);
      // Saved in hush.log too, so it can be checked later.
      api.logUiError(text).catch(() => {});
    }
    return false;
  }
}

/** Waits between attempts while Hush is starting, which can be slow after a restart. */
export const RETRY_DELAYS_MS = [250, 500, 1000, 2000, 4000];

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** Tries quietly, then shows the error if the last attempt fails too. */
async function withRetries(
  attempt: (options: { quiet: boolean }) => Promise<boolean>,
  stopped: () => boolean,
): Promise<boolean> {
  for (const delay of RETRY_DELAYS_MS) {
    if (await attempt({ quiet: true })) return true;
    if (stopped()) return false;
    await sleep(delay);
  }
  return attempt({ quiet: false });
}

/** Makes a refresh function that ignores older replies that arrive late. */
function refresher<T>(fetch: () => Promise<T>, apply: (value: T) => void) {
  let latest = 0;
  return (options: { quiet?: boolean } = {}) => {
    const request = ++latest;
    let failure: unknown = null;
    return run(async () => {
      try {
        const value = await fetch();
        if (request === latest) apply(value);
      } catch (error) {
        failure = error;
        throw error;
      }
    }, options).then((ok) => ({ ok, failure }));
  };
}

const fetchLibrary = refresher(api.getLibrary, ({ folder, tracks }) =>
  set({
    folder,
    tracks,
    trackById: new Map(tracks.map((t) => [t.id, t])),
    loaded: true,
    loadError: null,
  }),
);

/** Loads the library. If it has never loaded, says so instead of looking empty. */
export async function refreshLibrary(options: { quiet?: boolean } = {}): Promise<boolean> {
  const { ok, failure } = await fetchLibrary(options);
  if (!ok && !options.quiet && !get().loaded) {
    set({ loadError: failure === null ? "Hush couldn't load your library." : errorText(failure) });
  }
  return ok;
}

/** Turns a refresher into a function that returns only whether it worked. */
function succeeded(refresh: (options?: { quiet?: boolean }) => Promise<{ ok: boolean }>) {
  return async (options: { quiet?: boolean } = {}) => (await refresh(options)).ok;
}

const refreshEntries = refresher(
  async () => {
    const { view } = get();
    if (view.kind !== "playlist") return null;
    return { playlistId: view.id, items: await api.getPlaylistEntries(view.id) };
  },
  (entries) => set({ entries }),
);

const refreshPlaylists = succeeded(
  refresher(api.getPlaylists, (playlists) => {
    set({ playlists });
    const { view } = get();
    if (view.kind === "playlist" && !playlists.some((p) => p.id === view.id)) {
      openView({ kind: "library" });
    } else {
      void refreshEntries();
    }
  }),
);

const refreshDownloads = succeeded(
  refresher(api.getDownloads, (jobs) =>
    set((s) => {
      // Forget progress from earlier attempts, so a retry starts at 0%.
      const running = new Set(jobs.filter((j) => j.state === "downloading").map((j) => j.id));
      const progress = Object.fromEntries(
        Object.entries(s.progress).filter(([id]) => running.has(id)),
      );
      return { jobs, progress };
    }),
  ),
);

export function openView(view: View) {
  set({ view, entries: null });
  void refreshEntries();
}

function applyPlayer(player: PlayerState) {
  set({ player, positionMs: player.positionMs });
}

/**
 * Loads everything and keeps it up to date. Returns a function that stops the updates.
 * Each part loads and retries on its own, so one failure can't leave the rest empty.
 */
export function connect(): () => void {
  let stopped = false;
  let playerUpdated = false;
  const stops: (() => void)[] = [];
  const isStopped = () => stopped;

  function on<T>(event: string, handle: (value: T) => void): Promise<boolean> {
    return withRetries(
      (options) =>
        run(async () => {
          const stop = await listen<T>(event, (e) => handle(e.payload));
          if (stopped) stop();
          else stops.push(stop);
        }, options),
      isStopped,
    );
  }

  const onVisibility = () => {
    void run(() => api.setUiVisible(!document.hidden), { quiet: true });
  };
  // Files may have been moved, or a drive connected, while another app was in use.
  const onFocus = () => void refreshLibrary();
  document.addEventListener("visibilitychange", onVisibility);
  window.addEventListener("focus", onFocus);
  stops.push(() => {
    document.removeEventListener("visibilitychange", onVisibility);
    window.removeEventListener("focus", onFocus);
  });

  // Listening starts before loading, so no changes are missed.
  void on("library-changed", () => void refreshLibrary());
  void on("playlists-changed", () => void refreshPlaylists());
  void on("downloads-changed", () => void refreshDownloads());
  void on<{ id: string; percent: number }>("download-progress", ({ id, percent }) =>
    set((s) => ({ progress: { ...s.progress, [id]: percent } })),
  );
  void on<PlayerState>("player-changed", (player) => {
    playerUpdated = true;
    applyPlayer(player);
  });
  void on<number>("player-position", (positionMs) => set({ positionMs }));
  void on<string>("player-error", (message) => toast(message, true));

  onVisibility();
  void withRetries(refreshLibrary, isStopped);
  void withRetries(refreshPlaylists, isStopped);
  void withRetries(refreshDownloads, isStopped);
  void withRetries(
    (options) =>
      run(async () => {
        const player = await api.getPlayer();
        // An update that arrived while loading is newer than this reply.
        if (!playerUpdated) applyPlayer(player);
      }, options),
    isStopped,
  );

  return () => {
    stopped = true;
    for (const stop of stops) stop();
  };
}
