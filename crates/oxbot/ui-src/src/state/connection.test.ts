import { local } from "./store";
import { describe, expect, it } from "vitest";
import type { AppSettings, ServerMsg } from "../net/protocol";
import { connectionReducer, initialConnection } from "./connection";

const server = (msg: ServerMsg) => ({ kind: "server", msg }) as const;

const settings: AppSettings = {
  version: "0.1.0",
  data_dir: "/tmp/oxbot",
  launch_at_login: null,
  you: "Jay",
  home_area: "",
  week_start: "sunday", home_country: "",
  home_computer: true,
  admin: true,
  usage_alerts: true,
  fresh_after_hours: 6,
  task_plans: false,
  dictation: false,
  owner: true,
  dev_tools: false,
  owner_name: "Jay",
  openrouter_ready: false,
  codex_ready: false,
  keychain_waiting: false,
  keep_awake: null,
  update: null,
};

describe("connection reducer", () => {
  it("starts connecting, with no server yet", () => {
    expect(initialConnection.status).toBe("connecting");
    expect(initialConnection.serverName).toBe("");
  });

  it("takes the server's name, version and start time from hello", () => {
    const next = connectionReducer(
      initialConnection,
      server({
        type: "hello",
        protocol_version: 1,
        server_name: "jays-mac",
        server_version: "0.1.0",
        started_ms: 42,
        test: false,
      features: [],
      }),
    );
    expect(next.serverName).toBe("jays-mac");
    expect(next.serverVersion).toBe("0.1.0");
    expect(next.startedMs).toBe(42);
  });

  it("keeps the settings without the message tag", () => {
    const next = connectionReducer(initialConnection, server({ type: "settings", ...settings }));
    expect(next.settings).toEqual(settings);
    expect(next.settings).not.toHaveProperty("type");
  });

  it("remembers a connection opened once, even after it closes", () => {
    const open = connectionReducer(initialConnection, { kind: "status", status: "open" });
    expect(open.everConnected).toBe(true);
    const closed = connectionReducer(open, { kind: "status", status: "closed" });
    expect(closed.status).toBe("closed");
    expect(closed.everConnected).toBe(true);
  });

  it("returns the same object when nothing changed", () => {
    expect(connectionReducer(initialConnection, { kind: "status", status: "connecting" })).toBe(
      initialConnection,
    );
    expect(
      connectionReducer(initialConnection, server({ type: "bots", bots: [] })),
    ).toBe(initialConnection);
  });

  it("says it's updating while new things come, and stops when the link goes", () => {
    let s = connectionReducer(initialConnection, local("connection/updating", { on: true }));
    expect(s.updating).toBe(true);
    s = connectionReducer(s, { kind: "status", status: "waking" });
    expect(s.updating).toBe(true);
    s = connectionReducer(s, { kind: "status", status: "open" });
    expect(s.updating).toBe(true);
    s = connectionReducer(s, local("connection/updating", { on: false }));
    expect(s.updating).toBe(false);
    s = connectionReducer(connectionReducer(s, local("connection/updating", { on: true })), { kind: "status", status: "asleep" });
    expect(s.updating).toBe(false);
  });
});
