import { useDeferredValue, useMemo, useState } from "react";
import { api, type Playlist } from "../lib/api";
import { run, useStore, type View } from "../lib/store";
import { firstPlayable, playbackFrom, searchRows, type Row } from "../lib/tracks";
import { Icon } from "./Icon";
import { TrackList } from "./TrackList";

interface Props {
  view: Extract<View, { kind: "library" | "liked" | "playlist" }>;
}

/** The Library, Liked and playlist pages. */
export function TracksView({ view }: Props) {
  const tracks = useStore((s) => s.tracks);
  const trackById = useStore((s) => s.trackById);
  const entries = useStore((s) => s.entries);
  const loaded = useStore((s) => s.loaded);
  const playlist = useStore((s) =>
    view.kind === "playlist" ? s.playlists.find((p) => p.id === view.id) : undefined,
  );
  const [query, setQuery] = useState("");
  // Typing stays smooth, even while a large list updates.
  const search = useDeferredValue(query);

  const playlistId = view.kind === "playlist" ? view.id : null;
  const rows = useMemo<Row[]>(() => {
    if (playlistId !== null) {
      if (entries?.playlistId !== playlistId) return [];
      return entries.items.flatMap((entry, index) => {
        const track = trackById.get(entry.trackId);
        return track ? [{ key: entry.id, entryId: entry.id, track, index }] : [];
      });
    }
    const shown = view.kind === "liked" ? tracks.filter((t) => t.liked) : tracks;
    return shown.map((track, index) => ({ key: track.id, track, index }));
  }, [playlistId, view.kind, entries, tracks, trackById]);
  const found = useMemo(() => searchRows(rows, search), [rows, search]);

  const title =
    view.kind === "library" ? "Library" : view.kind === "liked" ? "Liked" : playlist?.name;
  const ready = loaded && (playlistId === null || entries?.playlistId === playlistId);
  const first = firstPlayable(found);

  function playAll() {
    const playback = playbackFrom(found, first);
    if (playback) void run(() => api.playTracks(playback.trackIds, playback.start));
  }

  return (
    <section className="page" aria-label={title}>
      <header className="page-header">
        <div>
          <h1>{title}</h1>
          <p className="hint">{rows.length === 1 ? "1 song" : `${rows.length} songs`}</p>
        </div>
        <div className="page-actions">
          <button type="button" className="primary" disabled={first < 0} onClick={playAll}>
            <Icon name="play" /> Play
          </button>
          {playlist && <PlaylistButtons playlist={playlist} />}
          <label className="search">
            <Icon name="search" />
            <input
              id="search-input"
              type="search"
              aria-label={`Search ${title}`}
              placeholder="Search"
              title="Search (Ctrl+F)"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </label>
        </div>
      </header>
      {found.length > 0 ? (
        <TrackList
          label={title ?? "Songs"}
          rows={found}
          extraItems={({ entryId }) =>
            entryId
              ? [
                  {
                    label: "Remove from this playlist",
                    run: () => void run(() => api.removePlaylistEntry(entryId)),
                  },
                ]
              : []
          }
          onMove={
            // Positions in search results don't match positions in the playlist.
            playlistId !== null && found === rows
              ? ({ entryId }, newIndex) => {
                  if (entryId) void run(() => api.movePlaylistEntry(entryId, newIndex));
                }
              : undefined
          }
        />
      ) : (
        ready && <Empty view={view} searching={rows.length > 0} />
      )}
    </section>
  );
}

function PlaylistButtons({ playlist }: { playlist: Playlist }) {
  return (
    <>
      <button
        type="button"
        onClick={() => useStore.setState({ modal: { kind: "playlistName", playlist } })}
      >
        Rename
      </button>
      <button
        type="button"
        onClick={() => useStore.setState({ modal: { kind: "deletePlaylist", playlist } })}
      >
        Delete
      </button>
    </>
  );
}

function Empty({ view, searching }: Props & { searching: boolean }) {
  const [heading, text] = searching
    ? ["No matches", "Try a different title or artist."]
    : view.kind === "library"
      ? ["Your library is empty", "Paste a YouTube link above to add your first song."]
      : view.kind === "liked"
        ? ["No liked songs yet", "Select the heart next to a song to add it here."]
        : [
            "This playlist is empty",
            "In your library, open a song's menu and choose “Add to playlist”.",
          ];
  return (
    <div className="empty">
      <Icon name="music" />
      <h2>{heading}</h2>
      <p>{text}</p>
    </div>
  );
}
