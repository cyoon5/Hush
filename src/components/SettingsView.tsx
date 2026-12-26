import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { run, toast, useStore } from "../lib/store";
import { PhoneSettings } from "./PhoneSettings";

const SHORTCUTS = [
  ["Space", "Play or pause"],
  ["Ctrl + Right / Left", "Next or previous song"],
  ["Shift + Right / Left", "Skip 10 seconds forward or back"],
  ["Ctrl + Up / Down", "Change the volume"],
  ["Ctrl + F", "Search"],
  ["Ctrl + L", "Paste a YouTube link"],
];

export function SettingsView() {
  const folder = useStore((s) => s.folder);
  const isEmpty = useStore((s) => s.tracks.length === 0);
  const [version, setVersion] = useState("");
  const [updating, setUpdating] = useState(false);

  useEffect(() => {
    void run(async () => setVersion(await api.appVersion()));
  }, []);

  async function importFiles() {
    await run(async () => {
      const added = await api.importLibraryFiles();
      toast(
        added === 0
          ? "No new MP3s found in your music folder."
          : `Added ${added} ${added === 1 ? "song" : "songs"} from your music folder.`,
      );
    });
  }

  async function updateDownloader() {
    setUpdating(true);
    await run(async () => {
      const installed = await api.updateDownloader();
      toast(`The downloader is up to date (version ${installed}).`);
    });
    setUpdating(false);
  }

  return (
    <section className="page settings" aria-label="Settings">
      <header className="page-header">
        <h1>Settings</h1>
      </header>
      <div className="settings-body">
        <section>
          <h2>Music folder</h2>
          <p className="path">{folder && "path" in folder ? folder.path : "Not chosen yet"}</p>
          <p className="hint">
            Your songs are normal MP3 files in this folder. Use Hush to rename or delete them.
            MP3s you put in this folder are added when Hush starts, or when you click Add MP3s.
            {isEmpty
              ? " You can change the folder until you add your first song."
              : " The folder can't be changed while your library has songs."}
          </p>
          <div className="page-actions">
            <button
              type="button"
              disabled={folder?.state !== "ready"}
              onClick={() => void run(api.openLibraryFolder)}
            >
              Open folder
            </button>
            <button
              type="button"
              disabled={folder?.state !== "ready"}
              onClick={() => void importFiles()}
            >
              Add MP3s
            </button>
            {isEmpty && (
              <button type="button" onClick={() => void run(api.chooseLibraryFolder)}>
                Change folder
              </button>
            )}
          </div>
        </section>
        <PhoneSettings />
        <section>
          <h2>YouTube downloader</h2>
          <p className="hint">
            YouTube changes often. If downloads stop working, update the downloader. This gets
            the latest official version of yt-dlp.
          </p>
          <button type="button" disabled={updating} onClick={() => void updateDownloader()}>
            {updating ? "Updating…" : "Update downloader"}
          </button>
        </section>
        <section>
          <h2>Keyboard shortcuts</h2>
          <dl className="shortcuts">
            {SHORTCUTS.map(([keys, action]) => (
              <div key={keys}>
                <dt>{keys}</dt>
                <dd>{action}</dd>
              </div>
            ))}
          </dl>
        </section>
        {version && <p className="hint">Hush {version}</p>}
      </div>
    </section>
  );
}
