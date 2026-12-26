import { useEffect, useState } from "react";
import { api, type PhoneSharing } from "../lib/api";
import { run } from "../lib/store";

/** Turns sharing with the phone app on or off, and shows what to type on the phone. */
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

  return (
    <section>
      <h2>Phone</h2>
      <p className="hint">
        Lets the Hush phone app copy your songs, playlists and likes while Hush is open and both
        devices are on the same network. Only use this on a network you trust.
      </p>
      {phone?.on && (
        <dl className="shortcuts">
          <div>
            <dt>Address</dt>
            <dd className="phone-detail">{phone.address ?? "Not connected to a network"}</dd>
          </div>
          <div>
            <dt>Code</dt>
            <dd className="phone-detail">{phone.code}</dd>
          </div>
        </dl>
      )}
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
            title="Phones using the old code will be disconnected"
            onClick={() => void update(api.newPhoneCode)}
          >
            New code
          </button>
        )}
      </div>
    </section>
  );
}
