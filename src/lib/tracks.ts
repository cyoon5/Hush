import type { Track } from "./api";

/** A song in a list. `entryId` is set only in playlists, where a song can appear twice. */
export interface Row {
  key: string;
  track: Track;
  entryId?: string;
  /** The row's position before searching. */
  index: number;
}

export function formatTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, "0");
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
    : `${minutes}:${seconds}`;
}

/** Ignores capitalization and accents, so "cafe" matches "Café". */
export function normalize(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase();
}

/** Keeps rows whose title or artist contains every search word. */
export function searchRows(rows: Row[], query: string): Row[] {
  const words = normalize(query).split(/\s+/).filter(Boolean);
  if (words.length === 0) return rows;
  return rows.filter(({ track }) => {
    const text = normalize(`${track.title} ${track.artist}`);
    return words.every((word) => text.includes(word));
  });
}

/** The songs to play when a row is chosen, without missing ones. */
export function playbackFrom(
  rows: Row[],
  chosen: number,
): { trackIds: string[]; start: number } | null {
  if (!rows[chosen] || rows[chosen].track.missing) return null;
  const available = (row: Row) => !row.track.missing;
  return {
    trackIds: rows.filter(available).map((row) => row.track.id),
    start: rows.slice(0, chosen).filter(available).length,
  };
}

/** The first song that can be played, or -1. */
export function firstPlayable(rows: Row[]): number {
  return rows.findIndex((row) => !row.track.missing);
}

/** The final position of a row dropped before or after another row. */
export function dropIndex(from: number, over: number, after: boolean): number {
  const insertAt = over + (after ? 1 : 0);
  return from < insertAt ? insertAt - 1 : insertAt;
}
