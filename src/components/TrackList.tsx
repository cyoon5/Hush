import { useVirtualizer } from "@tanstack/react-virtual";
import { useRef, useState, type DragEvent, type MouseEvent } from "react";
import { api } from "../lib/api";
import { run, toast, useStore, type MenuItem } from "../lib/store";
import { dropIndex, formatTime, playbackFrom, type Row } from "../lib/tracks";
import { Artwork } from "./Artwork";
import { Icon } from "./Icon";

const ROW_HEIGHT = 60;

interface Props {
  label: string;
  rows: Row[];
  /** The row that is playing. If not set, every copy of the current song is highlighted. */
  currentIndex?: number | null;
  /** Replaces the default action, which plays this list from the chosen row. */
  onPlay?: (row: Row) => void;
  /** Adds menu items before the standard ones. */
  extraItems?: (row: Row) => MenuItem[];
  /** Turns on reordering. Rows must not be filtered when this is set. */
  onMove?: (row: Row, newIndex: number) => void;
}

function trackMenu({ track }: Row): MenuItem[] {
  const open = (modal: ReturnType<typeof useStore.getState>["modal"]) => () =>
    useStore.setState({ modal });
  const items: MenuItem[] = [];
  if (track.missing) {
    items.push({
      label: "Find file…",
      run: () =>
        void run(async () => {
          if (await api.findTrackFile(track.id)) toast("The MP3 is back in your library.");
        }),
    });
  } else {
    items.push(
      { label: "Play next", run: () => void run(() => api.enqueue(track.id, true)) },
      { label: "Add to queue", run: () => void run(() => api.enqueue(track.id, false)) },
    );
  }
  items.push(
    { label: "Add to playlist…", run: open({ kind: "addToPlaylist", track }) },
    { label: "Edit details…", run: open({ kind: "editTrack", track }) },
    { label: "Delete from library…", danger: true, run: open({ kind: "deleteTrack", track }) },
  );
  return items;
}

/** A song list that only renders visible rows, so large libraries stay fast. */
export function TrackList({ label, rows, currentIndex, onPlay, extraItems, onMove }: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const currentId = useStore((s) => s.player?.trackId);
  const playing = useStore((s) => s.player?.playing ?? false);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [drop, setDrop] = useState<{ over: number; after: boolean } | null>(null);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    getItemKey: (index) => rows[index]?.key ?? index,
    overscan: 8,
  });

  function play(position: number) {
    const row = rows[position];
    if (!row) return;
    if (onPlay) return onPlay(row);
    const playback = playbackFrom(rows, position);
    if (playback) void run(() => api.playTracks(playback.trackIds, playback.start));
    else toast("This song's MP3 is missing. Open its menu and choose “Find file”.", true);
  }

  function openMenu(event: MouseEvent, row: Row, position: number) {
    event.preventDefault();
    const items = [...(extraItems?.(row) ?? []), ...trackMenu(row)];
    if (onMove) {
      // Also lets people reorder songs with the keyboard.
      if (position > 0) items.push({ label: "Move up", run: () => onMove(row, position - 1) });
      if (position < rows.length - 1) {
        items.push({ label: "Move down", run: () => onMove(row, position + 1) });
      }
    }
    // Keyboard clicks don't have a position, so use the button's.
    const box = event.currentTarget.getBoundingClientRect();
    const fromKeyboard = event.clientX === 0 && event.clientY === 0;
    useStore.setState({
      menu: {
        x: fromKeyboard ? box.left : event.clientX,
        y: fromKeyboard ? box.bottom : event.clientY,
        items,
      },
    });
  }

  function onDragOver(event: DragEvent, over: number) {
    if (dragFrom === null) return;
    event.preventDefault();
    const box = event.currentTarget.getBoundingClientRect();
    const after = event.clientY > box.top + box.height / 2;
    if (drop?.over !== over || drop.after !== after) setDrop({ over, after });
  }

  function endDrag() {
    setDragFrom(null);
    setDrop(null);
  }

  function onDrop(event: DragEvent) {
    event.preventDefault();
    if (onMove && dragFrom !== null && drop) {
      const row = rows[dragFrom];
      const to = dropIndex(dragFrom, drop.over, drop.after);
      if (row && to !== dragFrom) onMove(row, to);
    }
    endDrag();
  }

  return (
    <div className="track-scroller" ref={scroller}>
      <div
        role="list"
        aria-label={label}
        className="track-list"
        style={{ height: virtualizer.getTotalSize() }}
      >
        {virtualizer.getVirtualItems().map((item) => {
          const row = rows[item.index];
          if (!row) return null;
          const { track } = row;
          const isCurrent =
            currentIndex === undefined ? track.id === currentId : item.index === currentIndex;
          const dropClass =
            drop?.over === item.index ? (drop.after ? " drop-after" : " drop-before") : "";
          return (
            <div
              key={item.key}
              role="listitem"
              aria-setsize={rows.length}
              aria-posinset={item.index + 1}
              aria-current={isCurrent ? "true" : undefined}
              className={`track${track.missing ? " missing" : ""}${dropClass}`}
              style={{ height: item.size, transform: `translateY(${item.start}px)` }}
              draggable={onMove !== undefined}
              onDragStart={(e) => {
                e.dataTransfer.effectAllowed = "move";
                e.dataTransfer.setData("text/plain", track.title);
                setDragFrom(item.index);
              }}
              onDragOver={(e) => onDragOver(e, item.index)}
              onDrop={onDrop}
              onDragEnd={endDrag}
              onDoubleClick={(e) => {
                if (!(e.target as Element).closest("button")) play(item.index);
              }}
              onContextMenu={(e) => openMenu(e, row, item.index)}
            >
              <button
                type="button"
                className="art-button"
                aria-label={
                  isCurrent && playing ? `Pause ${track.title}` : `Play ${track.title}`
                }
                onClick={() => {
                  if (isCurrent) void run(api.togglePlay);
                  else play(item.index);
                }}
              >
                <Artwork trackId={track.id} />
                <span className="art-overlay">
                  <Icon name={isCurrent && playing ? "pause" : "play"} />
                </span>
              </button>
              <div className="track-text">
                <div className="track-title" title={track.title}>
                  {track.title}
                </div>
                <div className="track-artist">
                  {track.missing && <span className="badge">Missing</span>}
                  {track.artist || "Unknown artist"}
                </div>
              </div>
              <button
                type="button"
                className="icon-button like"
                aria-label={`Like ${track.title}`}
                aria-pressed={track.liked}
                onClick={() => void run(() => api.setLiked(track.id, !track.liked))}
              >
                <Icon name="heart" filled={track.liked} />
              </button>
              <span className="track-time">{formatTime(track.durationMs)}</span>
              <button
                type="button"
                className="icon-button"
                aria-label={`More options for ${track.title}`}
                aria-haspopup="menu"
                onClick={(e) => openMenu(e, row, item.index)}
              >
                <Icon name="more" />
              </button>
            </div>
          );
        })}
      </div>
    </div>
  );
}
