import { useEffect, useRef, useState } from "react";
import { resolveApiUrl } from "@/api/client";

export type StreamStatus = "idle" | "connecting" | "open" | "reconnecting" | "closed";

/** Event names we subscribe to. Servers may emit unnamed (`message`) events or
 *  name them after the ProgressEvent tag; both are handled. */
export const DEFAULT_EVENT_NAMES = [
  "message",
  "progress",
  "stage",
  "task_started",
  "task_finished",
  "log",
  "completed",
  "failed",
  "job",
  "index",
  "review",
];

export interface StreamMessage<T> {
  /** SSE event name (`message` when unnamed). */
  type: string;
  data: T;
  lastEventId: string;
}

export interface EventStreamOptions<T> {
  onMessage: (msg: StreamMessage<T>) => void;
  onOpen?: () => void;
  eventNames?: string[];
  /** First retry delay; doubles each failure up to maxDelayMs. */
  baseDelayMs?: number;
  maxDelayMs?: number;
  /** Stop reconnecting after the server sends one of these event types. */
  terminalTypes?: string[];
  /** Injected for tests. */
  EventSourceImpl?: typeof EventSource;
  setTimeoutImpl?: (fn: () => void, ms: number) => unknown;
  clearTimeoutImpl?: (h: unknown) => void;
}

/**
 * Framework-free connection manager: opens an EventSource, parses JSON data,
 * and on error closes and reconnects with capped exponential backoff.
 * (We manage retries ourselves so behaviour is identical across browsers and
 * so a 4xx from the stream does not spin forever at the browser's 3s default.)
 */
export class EventStreamConnection<T = unknown> {
  status: StreamStatus = "idle";
  attempts = 0;
  private es: EventSource | null = null;
  private timer: unknown = null;
  private stopped = false;
  private listeners: Array<(s: StreamStatus) => void> = [];

  constructor(
    private readonly url: string,
    private readonly opts: EventStreamOptions<T>,
  ) {}

  onStatus(fn: (s: StreamStatus) => void) {
    this.listeners.push(fn);
  }

  private setStatus(s: StreamStatus) {
    this.status = s;
    for (const l of this.listeners) l(s);
  }

  nextDelay(): number {
    const base = this.opts.baseDelayMs ?? 1000;
    const max = this.opts.maxDelayMs ?? 30_000;
    return Math.min(max, base * 2 ** Math.max(0, this.attempts - 1));
  }

  start() {
    this.stopped = false;
    this.connect();
  }

  private connect() {
    if (this.stopped) return;
    const Impl = this.opts.EventSourceImpl ?? (typeof EventSource !== "undefined" ? EventSource : null);
    if (!Impl) {
      this.setStatus("closed");
      return;
    }
    this.setStatus(this.attempts === 0 ? "connecting" : "reconnecting");
    // Root-relative stream URLs ("/api/...") follow VITE_API_BASE_URL like fetches do.
    const es = new Impl(resolveApiUrl(this.url), { withCredentials: true });
    this.es = es;
    es.onopen = () => {
      this.attempts = 0;
      this.setStatus("open");
      this.opts.onOpen?.();
    };
    es.onerror = () => {
      if (this.es !== es) return;
      es.close();
      this.es = null;
      if (this.stopped) return;
      this.attempts += 1;
      this.setStatus("reconnecting");
      const set = this.opts.setTimeoutImpl ?? ((fn, ms) => setTimeout(fn, ms));
      this.timer = set(() => {
        this.timer = null;
        this.connect();
      }, this.nextDelay());
    };
    const names = this.opts.eventNames ?? DEFAULT_EVENT_NAMES;
    for (const name of names) {
      es.addEventListener(name, (ev) => {
        const me = ev as MessageEvent<string>;
        let data: unknown = me.data;
        try {
          data = JSON.parse(me.data);
        } catch {
          /* keep raw string */
        }
        this.opts.onMessage({ type: name, data: data as T, lastEventId: me.lastEventId ?? "" });
        const tagged =
          data && typeof data === "object" && "event" in (data as object)
            ? String((data as { event: unknown }).event)
            : name;
        if (this.opts.terminalTypes?.includes(tagged) || this.opts.terminalTypes?.includes(name)) {
          this.stop();
        }
      });
    }
  }

  stop() {
    this.stopped = true;
    if (this.timer !== null) {
      const clear = this.opts.clearTimeoutImpl ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));
      clear(this.timer);
      this.timer = null;
    }
    this.es?.close();
    this.es = null;
    this.setStatus("closed");
  }
}

/**
 * Subscribe to an SSE endpoint. Pass `null` to disconnect.
 * The latest `onMessage` is always used (no need to memoize).
 */
export function useEventStream<T = unknown>(
  url: string | null,
  onMessage: (msg: StreamMessage<T>) => void,
  options: Omit<EventStreamOptions<T>, "onMessage"> = {},
): { status: StreamStatus; attempts: number } {
  const [state, setState] = useState<{ status: StreamStatus; attempts: number }>({ status: "idle", attempts: 0 });
  const handler = useRef(onMessage);
  handler.current = onMessage;
  const optsRef = useRef(options);
  optsRef.current = options;
  const terminalKey = (options.terminalTypes ?? []).join(",");

  useEffect(() => {
    if (!url) {
      setState({ status: "idle", attempts: 0 });
      return;
    }
    const conn = new EventStreamConnection<T>(url, {
      ...optsRef.current,
      onMessage: (m) => handler.current(m),
    });
    conn.onStatus((s) => setState({ status: s, attempts: conn.attempts }));
    conn.start();
    return () => conn.stop();
  }, [url, terminalKey]);

  return state;
}
