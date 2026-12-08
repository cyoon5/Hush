import { invoke } from "@tauri-apps/api/core";
import { expect, test, vi } from "vitest";
import { api, artUrl } from "./api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

test("commands use the names and arguments that Rust expects", async () => {
  vi.mocked(invoke).mockResolvedValue("0.1.0");
  await expect(api.appVersion()).resolves.toBe("0.1.0");
  expect(invoke).toHaveBeenLastCalledWith("app_version");

  await api.movePlaylistEntry("entry", 2);
  expect(invoke).toHaveBeenLastCalledWith("move_playlist_entry", {
    entryId: "entry",
    newIndex: 2,
  });

  // Rust only accepts whole, non-negative positions.
  await api.seek(1234.6);
  expect(invoke).toHaveBeenLastCalledWith("seek", { positionMs: 1235 });
  await api.seek(-5);
  expect(invoke).toHaveBeenLastCalledWith("seek", { positionMs: 0 });
});

test("cover links can't point to another path", () => {
  expect(artUrl("../x?y")).toBe("http://hush-art.localhost/..%2Fx%3Fy");
});
