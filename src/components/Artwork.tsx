import { useState } from "react";
import { artUrl } from "../lib/api";
import { Icon } from "./Icon";

/** A song's cover, or a music note if it doesn't have one. */
export function Artwork({ trackId }: { trackId: string | null }) {
  const [failedId, setFailedId] = useState<string | null>(null);
  return (
    <span className="artwork">
      {trackId && trackId !== failedId ? (
        <img
          src={artUrl(trackId)}
          alt=""
          draggable={false}
          decoding="async"
          onError={() => setFailedId(trackId)}
        />
      ) : (
        <Icon name="music" />
      )}
    </span>
  );
}
