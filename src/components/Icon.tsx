const PATHS = {
  play: "M8 5.5v13l11-6.5z",
  pause: "M8 5.5v13M16 5.5v13",
  next: "M6 6v12l9-6zM18 6v12",
  previous: "M18 6v12l-9-6zM6 6v12",
  shuffle: "M3 7h3.5l10 10H21M3 17h3.5l3-3M13.5 10l3-3H21M18.5 4.5 21 7l-2.5 2.5M18.5 14.5 21 17l-2.5 2.5",
  repeat: "M4 12V9a3 3 0 0 1 3-3h12M16.5 3.5 19 6l-2.5 2.5M20 12v3a3 3 0 0 1-3 3H5M7.5 20.5 5 18l2.5-2.5",
  heart: "M12 20S4 15 4 9.2A4.2 4.2 0 0 1 12 7a4.2 4.2 0 0 1 8 2.2C20 15 12 20 12 20z",
  music: "M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  download: "M12 4v11M7 10.5l5 5 5-5M5 20h14",
  queue: "M4 6h16M4 11h16M4 16h9M17 14v6l4-3z",
  settings:
    "M4 7h9M17 7h3M4 17h3M11 17h9M13 7a2 2 0 1 0 4 0 2 2 0 0 0-4 0zM7 17a2 2 0 1 0 4 0 2 2 0 0 0-4 0z",
  playlist: "M4 6h12M4 11h12M4 16h7M15 17.5h6M18 14.5v6",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  volume: "M4 10v4h3l5 4V6L7 10zM15.5 9a4.5 4.5 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11",
  muted: "M4 10v4h3l5 4V6L7 10zM16 9.5l5 5M21 9.5l-5 5",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l4.5 4.5",
  close: "M6 6l12 12M18 6 6 18",
  plus: "M12 5v14M5 12h14",
} as const;

const FILLED = new Set<IconName>(["play", "next", "previous"]);

export type IconName = keyof typeof PATHS;

interface Props {
  name: IconName;
  filled?: boolean;
}

/** Icons are decorative. Buttons that contain only an icon need their own label. */
export function Icon({ name, filled = FILLED.has(name) }: Props) {
  return (
    <svg
      className="icon"
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth={name === "more" ? 3 : name === "pause" ? 4 : 1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
