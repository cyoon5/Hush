import { useMemo } from "react";
import { api } from "../lib/api";
import { run, useStore } from "../lib/store";
import type { Row } from "../lib/tracks";
import { Icon } from "./Icon";
import { TrackList } from "./TrackList";

export function QueueView() {
  const queue = useStore((s) => s.player?.queue);
  const currentIndex = useStore((s) => s.player?.index ?? null);
  const trackById = useStore((s) => s.trackById);
  const rows = useMemo<Row[]>(
    () =>
      (queue ?? []).flatMap((id, index) => {
        const track = trackById.get(id);
        return track ? [{ key: `${index}-${id}`, track, index }] : [];
      }),
    [queue, trackById],
  );
  // If a song was just deleted, rows can briefly have different positions from the queue.
  const currentRow = rows.findIndex((row) => row.index === currentIndex);

  return (
    <section className="page" aria-label="Queue">
      <header className="page-header">
        <div>
          <h1>Queue</h1>
          <p className="hint">Songs play in this order.</p>
        </div>
      </header>
      {rows.length > 0 ? (
        <TrackList
          label="Queue"
          rows={rows}
          currentIndex={currentRow}
          onPlay={(row) => void run(() => api.jumpTo(row.index))}
          extraItems={(row) => [
            {
              label: "Remove from queue",
              run: () => void run(() => api.removeFromQueue(row.index)),
            },
          ]}
        />
      ) : (
        <div className="empty">
          <Icon name="queue" />
          <h2>Your queue is empty</h2>
          <p>Play a song or playlist to fill it.</p>
        </div>
      )}
    </section>
  );
}
