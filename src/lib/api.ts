import { invoke } from "@tauri-apps/api/core";

export interface Track {
  id: string;
  youtubeId: string;
  title: string;
  artist: string;
  durationMs: number;
  filename: string;
  size: number;
  liked: boolean;
  addedAt: number;
  missing: boolean;
}

export type LibraryFolder =
  | { state: "ready" | "unavailable"; path: string }
  | { state: "needsFolder" };

export interface LibraryView {
  folder: LibraryFolder;
  tracks: Track[];
}

export interface Playlist {
  id: string;
  name: string;
  trackCount: number;
}

export interface PlaylistEntry {
  id: string;
  trackId: string;
}

export type JobState =
  | "queued"
  | "fetching"
  | "downloading"
  | "converting"
  | "finalizing"
  | "ready"
  | "failed"
  | "cancelled";

export interface Job {
  id: string;
  youtubeId: string;
  state: JobState;
  title: string | null;
  error: string | null;
}

export type Repeat = "off" | "all" | "one";

export interface PlayerState {
  trackId: string | null;
  playing: boolean;
  positionMs: number;
  volume: number;
  shuffle: boolean;
  repeat: Repeat;
  queue: string[];
  index: number | null;
}

export interface PhoneSharing {
  on: boolean;
  address: string | null;
  /** An SVG path with one unit per square. Only present while sharing is on. */
  qr: { size: number; path: string } | null;
}

/** Typed wrappers for every Rust command. Components must not call `invoke` directly. */
export const api = {
  appVersion: () => invoke<string>("app_version"),

  getLibrary: () => invoke<LibraryView>("get_library"),
  setLiked: (trackId: string, liked: boolean) => invoke<void>("set_liked", { trackId, liked }),
  editTrack: (trackId: string, title: string, artist: string) =>
    invoke<void>("edit_track", { trackId, title, artist }),
  deleteTrack: (trackId: string) => invoke<void>("delete_track", { trackId }),
  findTrackFile: (trackId: string) => invoke<boolean>("find_track_file", { trackId }),
  chooseLibraryFolder: () => invoke<boolean>("choose_library_folder"),
  openLibraryFolder: () => invoke<void>("open_library_folder"),
  importLibraryFiles: () => invoke<number>("import_library_files"),

  getPlaylists: () => invoke<Playlist[]>("get_playlists"),
  getPlaylistEntries: (playlistId: string) =>
    invoke<PlaylistEntry[]>("get_playlist_entries", { playlistId }),
  createPlaylist: (name: string) => invoke<string>("create_playlist", { name }),
  renamePlaylist: (playlistId: string, name: string) =>
    invoke<void>("rename_playlist", { playlistId, name }),
  deletePlaylist: (playlistId: string) => invoke<void>("delete_playlist", { playlistId }),
  addToPlaylist: (playlistId: string, trackIds: string[]) =>
    invoke<void>("add_to_playlist", { playlistId, trackIds }),
  removePlaylistEntry: (entryId: string) => invoke<void>("remove_playlist_entry", { entryId }),
  movePlaylistEntry: (entryId: string, newIndex: number) =>
    invoke<void>("move_playlist_entry", { entryId, newIndex }),

  getDownloads: () => invoke<Job[]>("get_downloads"),
  addDownload: (link: string) => invoke<void>("add_download", { link }),
  cancelDownload: (jobId: string) => invoke<void>("cancel_download", { jobId }),
  retryDownload: (jobId: string) => invoke<void>("retry_download", { jobId }),
  clearFinishedDownloads: () => invoke<void>("clear_finished_downloads"),
  updateDownloader: () => invoke<string>("update_downloader"),

  getPlayer: () => invoke<PlayerState>("get_player"),
  playTracks: (trackIds: string[], start: number) =>
    invoke<void>("play_tracks", { trackIds, start }),
  togglePlay: () => invoke<void>("toggle_play"),
  next: () => invoke<void>("next_track"),
  previous: () => invoke<void>("previous_track"),
  seek: (positionMs: number) =>
    invoke<void>("seek", { positionMs: Math.max(0, Math.round(positionMs)) }),
  seekBy: (changeMs: number) => invoke<void>("seek_by", { changeMs }),
  setVolume: (volume: number) => invoke<void>("set_volume", { volume }),
  setShuffle: (shuffle: boolean) => invoke<void>("set_shuffle", { shuffle }),
  setRepeat: (repeat: Repeat) => invoke<void>("set_repeat", { repeat }),
  jumpTo: (index: number) => invoke<void>("jump_to", { index }),
  enqueue: (trackId: string, playNext: boolean) =>
    invoke<void>("enqueue", { trackId, playNext }),
  removeFromQueue: (index: number) => invoke<void>("remove_from_queue", { index }),
  setUiVisible: (visible: boolean) => invoke<void>("set_ui_visible", { visible }),
  getPhoneSharing: () => invoke<PhoneSharing>("get_phone_sharing"),
  setPhoneSharing: (on: boolean) => invoke<PhoneSharing>("set_phone_sharing", { on }),
  newPhoneCode: () => invoke<PhoneSharing>("new_phone_code"),
  logUiError: (message: string) => invoke<void>("log_ui_error", { message }),
};

/** Small cover images, which Rust serves by song ID. */
export function artUrl(trackId: string): string {
  return `http://hush-art.localhost/${encodeURIComponent(trackId)}`;
}
