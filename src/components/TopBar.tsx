import { useState, type FormEvent } from "react";
import { api } from "../lib/api";
import { run, toast } from "../lib/store";
import { Icon } from "./Icon";

/** The box for adding YouTube links. */
export function TopBar() {
  const [link, setLink] = useState("");
  const [adding, setAdding] = useState(false);

  async function add(event: FormEvent) {
    event.preventDefault();
    if (!link.trim() || adding) return;
    setAdding(true);
    if (await run(() => api.addDownload(link))) {
      setLink("");
      toast("Added to your downloads.");
    }
    setAdding(false);
  }

  return (
    <form className="top-bar" onSubmit={add}>
      <Icon name="download" />
      <input
        id="link-input"
        type="text"
        inputMode="url"
        aria-label="YouTube link"
        placeholder="Paste a YouTube link to save it as an MP3"
        title="Paste a link (Ctrl+L)"
        spellCheck={false}
        autoComplete="off"
        maxLength={2000}
        value={link}
        onChange={(e) => setLink(e.target.value)}
      />
      <button type="submit" className="primary" disabled={!link.trim() || adding}>
        Download
      </button>
    </form>
  );
}
