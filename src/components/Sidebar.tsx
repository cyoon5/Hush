import { openView, useStore, type View } from "../lib/store";
import { Icon, type IconName } from "./Icon";

const ACTIVE = new Set(["queued", "fetching", "downloading", "converting", "finalizing"]);

interface ItemProps {
  view: View;
  icon: IconName;
  label: string;
  count?: number;
}

function NavItem({ view, icon, label, count }: ItemProps) {
  const current = useStore((s) =>
    view.kind === "playlist"
      ? s.view.kind === "playlist" && s.view.id === view.id
      : s.view.kind === view.kind,
  );
  return (
    <button
      type="button"
      className="nav-item"
      aria-current={current ? "page" : undefined}
      title={label}
      onClick={() => openView(view)}
    >
      <Icon name={icon} />
      <span className="nav-label">{label}</span>
      {count ? <span className="count">{count}</span> : null}
    </button>
  );
}

export function Sidebar() {
  const playlists = useStore((s) => s.playlists);
  const activeDownloads = useStore((s) => s.jobs.filter((j) => ACTIVE.has(j.state)).length);
  return (
    <nav className="sidebar" aria-label="Main">
      <NavItem view={{ kind: "library" }} icon="music" label="Library" />
      <NavItem view={{ kind: "liked" }} icon="heart" label="Liked" />
      <NavItem
        view={{ kind: "downloads" }}
        icon="download"
        label="Downloads"
        count={activeDownloads}
      />
      <NavItem view={{ kind: "queue" }} icon="queue" label="Queue" />
      <div className="nav-heading">
        <h2>Playlists</h2>
        <button
          type="button"
          className="icon-button"
          aria-label="New playlist"
          title="New playlist"
          onClick={() => useStore.setState({ modal: { kind: "playlistName" } })}
        >
          <Icon name="plus" />
        </button>
      </div>
      <div className="nav-playlists">
        {playlists.length === 0 && <p className="hint">Your playlists will appear here.</p>}
        {playlists.map((p) => (
          <NavItem
            key={p.id}
            view={{ kind: "playlist", id: p.id }}
            icon="playlist"
            label={p.name}
            count={p.trackCount}
          />
        ))}
      </div>
      <NavItem view={{ kind: "settings" }} icon="settings" label="Settings" />
    </nav>
  );
}
