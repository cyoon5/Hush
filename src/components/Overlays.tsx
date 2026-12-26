import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { api, type Playlist, type Track } from "../lib/api";
import { dismissToast, openView, run, toast, useStore } from "../lib/store";
import { Icon } from "./Icon";

const closeModal = () => useStore.setState({ modal: null });

interface DialogProps {
  title: string;
  children: ReactNode;
  action?: { label: string; danger?: boolean; run: () => Promise<unknown> };
}

/** The browser's dialog element keeps keyboard focus inside it and closes with Escape. */
function Dialog({ title, children, action }: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!action || busy) return;
    setBusy(true);
    // If it fails, stay open so nothing typed is lost.
    if (await run(action.run)) closeModal();
    else setBusy(false);
  }

  return (
    <dialog
      ref={ref}
      aria-labelledby="dialog-title"
      onCancel={(e) => {
        e.preventDefault();
        closeModal();
      }}
    >
      <form onSubmit={submit}>
        <h2 id="dialog-title">{title}</h2>
        {children}
        <div className="dialog-actions">
          {/* For destructive actions, Cancel gets focus first. */}
          <button type="button" autoFocus={action?.danger} onClick={closeModal}>
            {action ? "Cancel" : "Close"}
          </button>
          {action && (
            <button type="submit" className={action.danger ? "danger" : "primary"} disabled={busy}>
              {action.label}
            </button>
          )}
        </div>
      </form>
    </dialog>
  );
}

function EditTrack({ track }: { track: Track }) {
  const [title, setTitle] = useState(track.title);
  const [artist, setArtist] = useState(track.artist);
  return (
    <Dialog
      title="Edit details"
      action={{ label: "Save", run: () => api.editTrack(track.id, title, artist) }}
    >
      <label>
        Title
        <input
          autoFocus
          required
          maxLength={300}
          value={title}
          onChange={(e) => setTitle(e.target.value)}
        />
      </label>
      <label>
        Artist
        <input maxLength={300} value={artist} onChange={(e) => setArtist(e.target.value)} />
      </label>
      <p className="hint">This also updates the MP3's details. Its filename changes to match the title.</p>
    </Dialog>
  );
}

function DeleteTrack({ track }: { track: Track }) {
  return (
    <Dialog
      title={`Delete “${track.title}”?`}
      action={{ label: "Delete", danger: true, run: () => api.deleteTrack(track.id) }}
    >
      <p>
        This removes the song from Hush and all playlists, and permanently deletes this file. You
        can't undo this.
      </p>
      <p className="path">{track.filename}</p>
    </Dialog>
  );
}

function PlaylistName({ playlist, track }: { playlist?: Playlist; track?: Track }) {
  const [name, setName] = useState(playlist?.name ?? "");

  async function save() {
    if (playlist) return api.renamePlaylist(playlist.id, name);
    const id = await api.createPlaylist(name);
    if (track) {
      // The playlist now exists. If adding the song fails, the dialog must still close so
      // that trying again doesn't create another playlist.
      if (await run(() => api.addToPlaylist(id, [track.id]))) toast("Added to the new playlist.");
    } else {
      openView({ kind: "playlist", id });
    }
  }

  return (
    <Dialog
      title={playlist ? "Rename playlist" : "New playlist"}
      action={{ label: playlist ? "Rename" : "Create", run: save }}
    >
      <label>
        Name
        <input
          autoFocus
          required
          maxLength={100}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </label>
    </Dialog>
  );
}

function AddToPlaylist({ track }: { track: Track }) {
  const playlists = useStore((s) => s.playlists);
  return (
    <Dialog title="Add to playlist">
      <p className="hint">{track.title}</p>
      <div className="choices">
        <button
          type="button"
          autoFocus
          onClick={() => useStore.setState({ modal: { kind: "playlistName", track } })}
        >
          <Icon name="plus" /> New playlist
        </button>
        {playlists.map((playlist) => (
          <button
            key={playlist.id}
            type="button"
            onClick={async () => {
              if (await run(() => api.addToPlaylist(playlist.id, [track.id]))) {
                toast(`Added to “${playlist.name}”.`);
                closeModal();
              }
            }}
          >
            <Icon name="playlist" /> <span className="nav-label">{playlist.name}</span>
          </button>
        ))}
      </div>
    </Dialog>
  );
}

function DeletePlaylist({ playlist }: { playlist: Playlist }) {
  return (
    <Dialog
      title={`Delete “${playlist.name}”?`}
      action={{ label: "Delete", danger: true, run: () => api.deletePlaylist(playlist.id) }}
    >
      <p>This deletes only the playlist. Its songs stay in your library.</p>
    </Dialog>
  );
}

export function Modals() {
  const modal = useStore((s) => s.modal);
  switch (modal?.kind) {
    case "editTrack":
      return <EditTrack key={modal.track.id} track={modal.track} />;
    case "deleteTrack":
      return <DeleteTrack key={modal.track.id} track={modal.track} />;
    case "addToPlaylist":
      return <AddToPlaylist key={modal.track.id} track={modal.track} />;
    case "playlistName":
      return <PlaylistName playlist={modal.playlist} track={modal.track} />;
    case "deletePlaylist":
      return <DeletePlaylist playlist={modal.playlist} />;
    default:
      return null;
  }
}

export function Menu() {
  const menu = useStore((s) => s.menu);
  const ref = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const element = ref.current;
    if (!menu || !element) return;
    const previousFocus = document.activeElement;
    // Keep the whole menu on screen.
    const { width, height } = element.getBoundingClientRect();
    element.style.left = `${Math.max(8, Math.min(menu.x, innerWidth - width - 8))}px`;
    element.style.top = `${Math.max(8, Math.min(menu.y, innerHeight - height - 8))}px`;
    element.querySelector("button")?.focus();

    const close = () => useStore.setState({ menu: null });
    const onPointerDown = (event: PointerEvent) => {
      if (!element.contains(event.target as Node)) close();
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
      // Put focus back, unless something else already has it.
      const active = document.activeElement;
      if ((!active || active === document.body) && previousFocus instanceof HTMLElement) {
        previousFocus.focus();
      }
    };
  }, [menu]);

  if (!menu) return null;

  function onKeyDown(event: KeyboardEvent) {
    // Don't let these keys also control the player.
    event.stopPropagation();
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      useStore.setState({ menu: null });
      return;
    }
    const buttons = [...(ref.current?.querySelectorAll("button") ?? [])];
    const current = buttons.findIndex((button) => button === document.activeElement);
    const target = {
      ArrowDown: current + 1,
      ArrowUp: current - 1,
      Home: 0,
      End: buttons.length - 1,
    }[event.key];
    if (target !== undefined) {
      event.preventDefault();
      buttons.at(target % buttons.length)?.focus();
    }
  }

  return (
    <div
      ref={ref}
      className="menu"
      role="menu"
      onKeyDown={onKeyDown}
      onContextMenu={(e) => e.preventDefault()}
    >
      {menu.items.map((item) => (
        <button
          key={item.label}
          type="button"
          role="menuitem"
          className={item.danger ? "danger-text" : undefined}
          onClick={() => {
            useStore.setState({ menu: null });
            item.run();
          }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}

export function Toasts() {
  const toasts = useStore((s) => s.toasts);
  return (
    <div className="toasts" aria-live="polite">
      {toasts.map(({ id, message, isError }) => (
        <div key={id} className={isError ? "toast error" : "toast"} role={isError ? "alert" : undefined}>
          <span>{message}</span>
          <button
            type="button"
            className="icon-button"
            aria-label="Dismiss"
            onClick={() => dismissToast(id)}
          >
            <Icon name="close" />
          </button>
        </div>
      ))}
    </div>
  );
}
