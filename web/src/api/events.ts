// Story 5.20 (AD-14; epic 4 story 4.3): the session's one events WebSocket.
// The server sends this session's private frames on it, a confirm token
// among them; the token goes to the `TokenWaiter` and nowhere else (no log,
// no storage). Later stories add the other events here.
import { parseTokenFrame, type TokenWaiter } from "../confirm/confirm";

export const EVENTS_PATH = "/api/v1/events";
/** The subprotocol that carries the session's CSRF value (am-server). */
export const WS_PROTOCOL_PREFIX = "am.csrf.";

/** What the page needs of a WebSocket. */
export interface EventSocket {
  addEventListener(type: "message", listener: (event: { data: unknown }) => void): void;
  close(): void;
}

export type OpenSocket = (url: string, protocol: string) => EventSocket;

/** The real page's socket opener. */
export function browserSocket(url: string, protocol: string): EventSocket {
  return new WebSocket(url, protocol);
}

/** The events URL on the page's own origin. */
export function eventsUrl(location: { protocol: string; host: string }): string {
  return `${location.protocol === "https:" ? "wss:" : "ws:"}//${location.host}${EVENTS_PATH}`;
}

/**
 * Story 5.2: the page's other frames (`step.updated`, `run.updated`, …),
 * handed raw to whoever listens (the org chart). A listener validates what
 * it reads; the bus keeps nothing.
 */
export class EventBus {
  private listeners = new Set<(raw: unknown) => void>();

  subscribe(listener: (raw: unknown) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  publish(raw: unknown): void {
    for (const listener of [...this.listeners]) listener(raw);
  }
}

/** Opens the session's socket; a confirm token goes to `waiter`, every other frame to `bus`. */
export function connectEvents(
  open: OpenSocket,
  url: string,
  csrf: string,
  waiter: TokenWaiter,
  bus?: EventBus,
): EventSocket {
  const socket = open(url, `${WS_PROTOCOL_PREFIX}${csrf}`);
  socket.addEventListener("message", (event) => {
    const frame = parseTokenFrame(event.data);
    if (frame !== null) waiter.receive(frame);
    else bus?.publish(event.data);
  });
  return socket;
}
