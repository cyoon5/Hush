import { useEffect, useState } from "react";
import { api, type PhoneSharing } from "../lib/api";
import { run } from "../lib/store";

/** The blank edge that scanners need around a QR code, in squares. */
const QR_EDGE = 4;

/** Turns sharing with the phone app on or off, and shows the QR code that connects a phone. */
export function PhoneSettings() {
  const [phone, setPhone] = useState<PhoneSharing | null>(null);
  const [busy, setBusy] = useState(false);

  async function update(action: () => Promise<PhoneSharing>) {
    setBusy(true);
    await run(async () => setPhone(await action()));
    setBusy(false);
  }

  useEffect(() => {
    void update(api.getPhoneSharing);
  }, []);

  const qr = phone?.qr;
  return (
    <section>
      <h2>Phone</h2>
      <p className="hint">
        Lets the Hush phone app copy your songs and playlists, and keeps your likes in sync, while
        Hush is open and both devices are on the same network. The connection is encrypted.
      </p>
      {qr && (
        <>
          <svg
            className="qr"
            role="img"
            aria-label="QR code for the Hush phone app"
            viewBox={`${-QR_EDGE} ${-QR_EDGE} ${qr.size + 2 * QR_EDGE} ${qr.size + 2 * QR_EDGE}`}
            shapeRendering="crispEdges"
          >
            <path d={qr.path} />
          </svg>
          <p className="hint">
            Scan this in the phone app. Don&rsquo;t share it, because it lets a phone connect to
            Hush.
          </p>
        </>
      )}
      {phone?.on && !qr && <p className="hint">Connect this PC to your network to add a phone.</p>}
      <div className="page-actions">
        <button
          type="button"
          disabled={!phone || busy}
          onClick={() => void update(() => api.setPhoneSharing(!phone?.on))}
        >
          {phone?.on ? "Turn off" : "Turn on"}
        </button>
        {phone?.on && (
          <button
            type="button"
            disabled={busy}
            title="Phones that are already connected will need to scan the new code"
            onClick={() => void update(api.newPhoneCode)}
          >
            New code
          </button>
        )}
      </div>
    </section>
  );
}
