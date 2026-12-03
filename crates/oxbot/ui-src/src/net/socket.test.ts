import { describe, expect, it, vi } from "vitest";
import { backoffMs, connect, socketUrl } from "./socket";

describe("socket address", () => {
  it("carries the key", () => {
    expect(socketUrl({ host: "127.0.0.1:7878", secure: false, key: "ab" })).toBe(
      "ws://127.0.0.1:7878/ws?k=ab",
    );
  });
  it("uses the test person instead of the key, and wss on https", () => {
    expect(socketUrl({ host: "h", secure: true, key: "ab", as: "Sam" })).toBe("wss://h/ws?as=Sam");
  });
  it("has no query without either", () => {
    expect(socketUrl({ host: "h", secure: false, key: "" })).toBe("ws://h/ws");
  });
  it("backs off up to 10 s (5 s on a phone)", () => {
    expect([0, 1, 2, 5].map((r) => backoffMs(r, false))).toEqual([500, 1000, 2000, 10000]);
    expect(backoffMs(9, true)).toBe(5000);
  });
});

/** A stand-in for the phone app's socket: the test says what happens. */
class FakePhoneSocket {
  readyState = 0;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onwaking?: () => void;
  onasleep?: () => void;
  sent: string[] = [];
  constructor(readonly wake: boolean) {}
  send(text: string) { this.sent.push(text); }
  close() { this.readyState = 3; }
}

describe("a home computer that sleeps", () => {
  it("stays asleep until something wakes it, then connects", () => {
    const made: FakePhoneSocket[] = [];
    const socket = connect({
      open: (wake) => {
        const s = new FakePhoneSocket(wake);
        made.push(s);
        return s as unknown as WebSocket;
      },
      phone: true,
    });
    const seen: string[] = [];
    socket.onStatus((s) => seen.push(s));
    // The first open doesn't wake it: the app says it's asleep.
    expect(made[0]?.wake).toBe(false);
    made[0]!.readyState = 3;
    made[0]!.onasleep?.();
    // A drop of an asleep socket isn't retried; reconnectNow asks again, still without waking.
    socket.reconnectNow();
    expect(made.map((s) => s.wake)).toEqual([false, false]);
    made[1]!.readyState = 3;
    made[1]!.onasleep?.();
    // Sending wakes it.
    socket.wake();
    const woken = made[2]!;
    expect(woken.wake).toBe(true);
    woken.onwaking?.();
    woken.readyState = 1;
    woken.onopen?.();
    expect(seen).toEqual(["asleep", "connecting", "asleep", "connecting", "waking", "open"]);
    // Connected: wake does nothing more.
    socket.wake();
    expect(made).toHaveLength(3);
  });
});

describe("the phone app opening", () => {
  it("wakes a sleeping home at once, and again when it comes back on screen", () => {
    const made: FakePhoneSocket[] = [];
    const socket = connect({
      open: (wake) => {
        const s = new FakePhoneSocket(wake);
        made.push(s);
        return s as unknown as WebSocket;
      },
      phone: true,
      wakeFirst: true,
    });
    expect(made[0]?.wake).toBe(true);
    made[0]!.readyState = 1;
    made[0]!.onopen?.();
    // In the background a while: parked.
    socket.park();
    made[0]!.onclose?.();
    // Back on screen: woken again (main.tsx calls wake on a phone).
    socket.wake();
    expect(made.map((s) => s.wake)).toEqual([true, true]);
  });
});

describe("in the background", () => {
  it("hangs up, isn't retried, and connects again when asked", () => {
    vi.useFakeTimers();
    const made: FakePhoneSocket[] = [];
    const socket = connect({
      open: (wake) => {
        const s = new FakePhoneSocket(wake);
        made.push(s);
        return s as unknown as WebSocket;
      },
      phone: true,
    });
    made[0]!.readyState = 1;
    made[0]!.onopen?.();
    socket.park();
    expect(made[0]!.readyState).toBe(3);
    made[0]!.onclose?.();
    // Parked: no retry, however long.
    vi.advanceTimersByTime(60_000);
    expect(made).toHaveLength(1);
    // Back on screen.
    socket.reconnectNow();
    expect(made).toHaveLength(2);
    // A later drop is retried as before.
    made[1]!.readyState = 3;
    made[1]!.onclose?.();
    vi.advanceTimersByTime(1000);
    expect(made).toHaveLength(3);
    vi.useRealTimers();
  });
});
