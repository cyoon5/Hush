import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { run } from "../lib/store";

const appWindow = getCurrentWindow();

/** Segoe MDL2 Assets glyphs, which Windows uses for its own window buttons. */
const GLYPHS = { minimize: "", maximize: "", restore: "", close: "" };

/**
 * Hush draws its own title bar so it matches the app. Dragging the empty area moves the window,
 * and double-clicking it maximizes the window.
 */
export function TitleBar() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let stopped = false;
    const update = () =>
      void run(async () => setMaximized(await appWindow.isMaximized()), { quiet: true });
    update();
    void appWindow.onResized(update).then((unlisten) => {
      if (stopped) unlisten();
      else stop = unlisten;
    });
    return () => {
      stopped = true;
      stop?.();
    };
  }, []);

  return (
    <header className="title-bar" data-tauri-drag-region>
      <div className="title-brand" data-tauri-drag-region>
        <img src="/favicon.png" alt="" width={16} height={16} data-tauri-drag-region />
        <span data-tauri-drag-region>Hush</span>
      </div>
      <div className="window-buttons">
        <button
          type="button"
          tabIndex={-1}
          aria-label="Minimize"
          title="Minimize"
          onClick={() => void run(() => appWindow.minimize())}
        >
          {GLYPHS.minimize}
        </button>
        <button
          type="button"
          tabIndex={-1}
          aria-label={maximized ? "Restore" : "Maximize"}
          title={maximized ? "Restore Down" : "Maximize"}
          onClick={() => void run(() => appWindow.toggleMaximize())}
        >
          {maximized ? GLYPHS.restore : GLYPHS.maximize}
        </button>
        <button
          type="button"
          tabIndex={-1}
          className="close"
          aria-label="Close"
          title="Close"
          onClick={() => void run(() => appWindow.close())}
        >
          {GLYPHS.close}
        </button>
      </div>
    </header>
  );
}
