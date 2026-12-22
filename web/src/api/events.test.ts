// Story 5.2 (review round 1, M3): the events socket reconnects when it drops,
// and tells the bus, so a page can read what it missed. Written first.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TokenWaiter } from "../confirm/confirm";
import { connectEvents, EventBus, type EventSocket } from "./events";

type Listener = (event: { data: unknown }) => void;

class FakeSocket implements EventSocket {
  listeners: Record<string, Listener[]> = {};
  closed = false;
  addEventListener(type: "message" | "open" | "close", listener: Listener): void {
    (this.listeners[type] ??= []).push(listener);
  }
  close(): void {
    this.closed = true;
  }
  emit(type: "message" | "open" | "close", data: unknown = undefined): void {
    for (const l of this.listeners[type] ?? []) l({ data });
  }
}

let sockets: FakeSocket[];
const open = () => {
  const s = new FakeSocket();
  sockets.push(s);
  return s;
};

beforeEach(() => {
  sockets = [];
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("connectEvents", () => {
  it("hands frames that are not tokens to the bus", () => {
    const bus = new EventBus();
    const seen: unknown[] = [];
    bus.subscribe((raw) => seen.push(raw));
    connectEvents(open, "ws://x/events", "csrf", new TokenWaiter(), bus);
    sockets[0]!.emit("message", '{"seq":1,"kind":"step.updated","data":{}}');
    expect(seen).toEqual(['{"seq":1,"kind":"step.updated","data":{}}']);
  });

  it("opens a new socket after a drop and says so once it is open again, not before", () => {
    const bus = new EventBus();
    const back = vi.fn();
    bus.subscribeReconnect(back);
    connectEvents(open, "ws://x/events", "csrf", new TokenWaiter(), bus);
    sockets[0]!.emit("open");
    expect(back).not.toHaveBeenCalled(); // the first open is not a reconnect
    sockets[0]!.emit("close");
    expect(sockets).toHaveLength(1);
    vi.advanceTimersByTime(1_000);
    expect(sockets).toHaveLength(2);
    expect(back).not.toHaveBeenCalled();
    sockets[1]!.emit("open");
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("frames from the new socket reach the bus too, and backs off while the server stays down", () => {
    const bus = new EventBus();
    const seen: unknown[] = [];
    bus.subscribe((raw) => seen.push(raw));
    connectEvents(open, "ws://x/events", "csrf", new TokenWaiter(), bus);
    sockets[0]!.emit("close");
    vi.advanceTimersByTime(1_000);
    sockets[1]!.emit("close"); // never opened
    vi.advanceTimersByTime(1_000);
    expect(sockets).toHaveLength(2); // the second wait is longer than the first
    vi.advanceTimersByTime(1_000);
    expect(sockets).toHaveLength(3);
    sockets[2]!.emit("open");
    sockets[2]!.emit("message", "frame");
    expect(seen).toEqual(["frame"]);
  });

  it("close() stops it for good: no new socket after the page closes it", () => {
    const socket = connectEvents(open, "ws://x/events", "csrf", new TokenWaiter(), new EventBus());
    socket.close();
    expect(sockets[0]!.closed).toBe(true);
    sockets[0]!.emit("close");
    vi.advanceTimersByTime(60_000);
    expect(sockets).toHaveLength(1);
  });
});
