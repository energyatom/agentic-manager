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
  addEventListener(type: "message" | "open" | "close", listener: (event: { data: unknown }) => void): void;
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

  private reconnectListeners = new Set<() => void>();

  /** Called when the socket is open again after a drop: events in between were missed. */
  subscribeReconnect(listener: () => void): () => void {
    this.reconnectListeners.add(listener);
    return () => this.reconnectListeners.delete(listener);
  }

  reconnected(): void {
    for (const listener of [...this.reconnectListeners]) listener();
  }
}

const RETRY_FIRST_MS = 1_000;
const RETRY_MAX_MS = 10_000;

/**
 * Opens the session's socket; a confirm token goes to `waiter`, every other
 * frame to `bus`. When the socket drops it is opened again (1 s, then twice as
 * long each time while the server stays down, to 10 s) until the page closes
 * it, and the bus is told once it is open again, so a listener can read what
 * it missed. The token handling is the same on every socket.
 */
export function connectEvents(
  open: OpenSocket,
  url: string,
  csrf: string,
  waiter: TokenWaiter,
  bus?: EventBus,
): EventSocket {
  let current: EventSocket;
  let stopped = false;
  let everOpened = false;
  let delay = RETRY_FIRST_MS;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const attach = () => {
    const socket = open(url, `${WS_PROTOCOL_PREFIX}${csrf}`);
    current = socket;
    socket.addEventListener("message", (event) => {
      const frame = parseTokenFrame(event.data);
      if (frame !== null) waiter.receive(frame);
      else bus?.publish(event.data);
    });
    socket.addEventListener("open", () => {
      delay = RETRY_FIRST_MS;
      if (everOpened) bus?.reconnected();
      everOpened = true;
    });
    socket.addEventListener("close", () => {
      if (stopped || socket !== current || timer !== null) return;
      timer = setTimeout(() => {
        timer = null;
        if (!stopped) attach();
      }, delay);
      delay = Math.min(delay * 2, RETRY_MAX_MS);
    });
  };
  attach();

  return {
    addEventListener: (type, listener) => current.addEventListener(type, listener),
    close: () => {
      stopped = true;
      if (timer !== null) clearTimeout(timer);
      timer = null;
      current.close();
    },
  };
}
