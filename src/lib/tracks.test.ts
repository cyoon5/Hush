import { expect, test } from "vitest";
import type { Track } from "./api";
import { dropIndex, firstPlayable, formatTime, playbackFrom, searchRows, type Row } from "./tracks";

function row(id: string, changes: Partial<Track> = {}): Row {
  const track: Track = {
    id,
    youtubeId: id,
    title: id,
    artist: "",
    durationMs: 1000,
    filename: `${id}.mp3`,
    size: 1,
    liked: false,
    addedAt: 0,
    missing: false,
    ...changes,
  };
  return { key: id, track, index: 0 };
}

test("formats times", () => {
  expect(formatTime(0)).toBe("0:00");
  expect(formatTime(634_578)).toBe("10:34");
  expect(formatTime(3_661_000)).toBe("1:01:01");
  expect(formatTime(-1)).toBe("0:00");
});

test("search ignores case, accents and word order", () => {
  const rows = [
    row("a", { title: "Café Song", artist: "Blender" }),
    row("b", { title: "밤편지", artist: "아이유" }),
  ];
  const found = (query: string) => searchRows(rows, query).map((r) => r.key);
  expect(found("  ")).toEqual(["a", "b"]);
  expect(found("BLENDER cafe")).toEqual(["a"]);
  expect(found("아이유")).toEqual(["b"]);
  expect(found("cafe 아이유")).toEqual([]);
});

test("searches 5,000 songs in under 100 ms", () => {
  const rows = Array.from({ length: 5000 }, (_, i) =>
    row(String(i), { title: `Sóng number ${i}`, artist: `Artist ${i % 100}` }),
  );
  const start = performance.now();
  expect(searchRows(rows, "song 4999")).toHaveLength(1);
  expect(performance.now() - start).toBeLessThan(100);
});

test("playback leaves out missing songs", () => {
  const rows = [row("a", { missing: true }), row("b"), row("c", { missing: true }), row("d")];
  expect(playbackFrom(rows, 3)).toEqual({ trackIds: ["b", "d"], start: 1 });
  expect(playbackFrom(rows, 0)).toBeNull();
  expect(playbackFrom(rows, 9)).toBeNull();
  expect(firstPlayable(rows)).toBe(1);
  expect(firstPlayable([])).toBe(-1);
});

test("dropping a row gives its final position", () => {
  const move = (from: number, over: number, after: boolean) => {
    const list = ["a", "b", "c", "d"];
    const [item] = list.splice(from, 1);
    list.splice(dropIndex(from, over, after), 0, item!);
    return list.join("");
  };
  expect(move(0, 2, true)).toBe("bcad");
  expect(move(0, 2, false)).toBe("bacd");
  expect(move(3, 0, false)).toBe("dabc");
  expect(move(3, 0, true)).toBe("adbc");
  expect(move(1, 1, true)).toBe("abcd");
  expect(move(1, 1, false)).toBe("abcd");
});
