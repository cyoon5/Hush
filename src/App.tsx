import { useEffect } from "react";
import { DownloadsView } from "./components/DownloadsView";
import { Menu, Modals, Toasts } from "./components/Overlays";
import { PlayerBar } from "./components/PlayerBar";
import { QueueView } from "./components/QueueView";
import { SettingsView } from "./components/SettingsView";
import { Sidebar } from "./components/Sidebar";
import { TitleBar } from "./components/TitleBar";
import { TopBar } from "./components/TopBar";
import { TracksView } from "./components/TracksView";
import { api } from "./lib/api";
import { handleShortcut, handleShortcutKeyUp } from "./lib/shortcuts";
import { connect, refreshLibrary, run, useStore } from "./lib/store";

function FolderNotice() {
  const folder = useStore((s) => s.folder);
  const loadError = useStore((s) => s.loadError);
  if (loadError) {
    return (
      <div className="notice" role="alert">
        <span>Hush couldn't load your library. Your songs haven't been changed. {loadError}</span>
        <button type="button" className="primary" onClick={() => void refreshLibrary()}>
          Try again
        </button>
      </div>
    );
  }
  if (!folder || folder.state === "ready") return null;
  if (folder.state === "needsFolder") {
    return (
      <div className="notice" role="alert">
        <span>
          Your Music folder is in OneDrive, which could upload your songs. Choose another folder
          before you download music.
        </span>
        <button
          type="button"
          className="primary"
          onClick={() => void run(api.chooseLibraryFolder)}
        >
          Choose folder
        </button>
      </div>
    );
  }
  return (
    <div className="notice" role="alert">
      <span>
        Hush can't find your music folder: <span className="path">{folder.path}</span> If it's on
        another drive, connect it. Your library hasn't been changed.
      </span>
      <button type="button" onClick={() => void refreshLibrary()}>
        Try again
      </button>
    </div>
  );
}

function CurrentView() {
  const view = useStore((s) => s.view);
  switch (view.kind) {
    case "downloads":
      return <DownloadsView />;
    case "queue":
      return <QueueView />;
    case "settings":
      return <SettingsView />;
    case "playlist":
      return <TracksView key={view.id} view={view} />;
    default:
      return <TracksView key={view.kind} view={view} />;
  }
}

export function App() {
  useEffect(connect, []);

  useEffect(() => {
    // Replaces the browser menu, which has options like Reload. Text boxes keep theirs so
    // that pasting with the mouse still works.
    const onContextMenu = (event: MouseEvent) => {
      if (!(event.target as Element).closest("input")) event.preventDefault();
    };
    window.addEventListener("keydown", handleShortcut);
    window.addEventListener("keyup", handleShortcutKeyUp);
    window.addEventListener("contextmenu", onContextMenu);
    return () => {
      window.removeEventListener("keydown", handleShortcut);
      window.removeEventListener("keyup", handleShortcutKeyUp);
      window.removeEventListener("contextmenu", onContextMenu);
    };
  }, []);

  return (
    <div className="app">
      <TitleBar />
      <Sidebar />
      <main>
        <TopBar />
        <FolderNotice />
        <CurrentView />
      </main>
      <PlayerBar />
      <Menu />
      <Modals />
      <Toasts />
    </div>
  );
}
