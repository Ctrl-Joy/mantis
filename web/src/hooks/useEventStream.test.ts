import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EventStreamConnection, useEventStream } from "./useEventStream";

class FakeES {
  static instances: FakeES[] = [];
  url: string;
  closed = false;
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  listeners = new Map<string, Array<(e: MessageEvent) => void>>();
  constructor(url: string) {
    this.url = url;
    FakeES.instances.push(this);
  }
  addEventListener(name: string, fn: (e: MessageEvent) => void) {
    this.listeners.set(name, [...(this.listeners.get(name) ?? []), fn]);
  }
  close() {
    this.closed = true;
  }
  emit(name: string, data: unknown) {
    for (const fn of this.listeners.get(name) ?? []) fn(new MessageEvent(name, { data: JSON.stringify(data) }));
  }
}
const ES = FakeES as unknown as typeof EventSource;
const last = () => FakeES.instances[FakeES.instances.length - 1]!;

beforeEach(() => {
  FakeES.instances = [];
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

describe("EventStreamConnection", () => {
  it("parses JSON messages from named and unnamed events", () => {
    const got: unknown[] = [];
    const c = new EventStreamConnection("/api/events", { EventSourceImpl: ES, onMessage: (m) => got.push([m.type, m.data]) });
    c.start();
    last().onopen?.();
    expect(c.status).toBe("open");
    last().emit("message", { event: "stage", stage: "plan" });
    last().emit("progress", { event: "progress", done: 1, total: 4 });
    expect(got).toEqual([["message", { event: "stage", stage: "plan" }], ["progress", { event: "progress", done: 1, total: 4 }]]);
  });

  it("reconnects with capped exponential backoff and resets after open", () => {
    const c = new EventStreamConnection("/s", { EventSourceImpl: ES, onMessage: () => {}, baseDelayMs: 100, maxDelayMs: 350 });
    c.start();
    expect(FakeES.instances).toHaveLength(1);
    last().onerror?.();
    expect(FakeES.instances[0]!.closed).toBe(true);
    expect(c.status).toBe("reconnecting");
    vi.advanceTimersByTime(99);
    expect(FakeES.instances).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(FakeES.instances).toHaveLength(2); // after 100ms
    last().onerror?.();
    vi.advanceTimersByTime(199);
    expect(FakeES.instances).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(FakeES.instances).toHaveLength(3); // after 200ms
    last().onerror?.();
    vi.advanceTimersByTime(350);
    expect(FakeES.instances).toHaveLength(4); // capped at 350 (not 400)
    last().onopen?.();
    expect(c.attempts).toBe(0);
    last().onerror?.();
    vi.advanceTimersByTime(100);
    expect(FakeES.instances).toHaveLength(5);
  });

  it("stops reconnecting after stop() and after a terminal event", () => {
    const c = new EventStreamConnection("/s", { EventSourceImpl: ES, onMessage: () => {}, baseDelayMs: 10, terminalTypes: ["completed"] });
    c.start();
    last().onerror?.();
    c.stop();
    vi.advanceTimersByTime(1000);
    expect(FakeES.instances).toHaveLength(1);
    expect(c.status).toBe("closed");

    const d = new EventStreamConnection("/s", { EventSourceImpl: ES, onMessage: () => {}, baseDelayMs: 10, terminalTypes: ["completed"] });
    d.start();
    last().emit("message", { event: "completed", summary: "x" });
    expect(last().closed).toBe(true);
    expect(d.status).toBe("closed");
  });
});

describe("useEventStream", () => {
  it("connects, reports status, delivers messages, and closes on unmount", () => {
    const seen: unknown[] = [];
    const { result, unmount, rerender } = renderHook(({ url }) => useEventStream(url, (m) => seen.push(m.data), { EventSourceImpl: ES, baseDelayMs: 50 }), { initialProps: { url: "/api/a" as string | null } });
    expect(result.current.status).toBe("connecting");
    act(() => last().onopen?.());
    expect(result.current.status).toBe("open");
    act(() => last().emit("message", { n: 1 }));
    expect(seen).toEqual([{ n: 1 }]);
    act(() => last().onerror?.());
    expect(result.current.status).toBe("reconnecting");
    act(() => void vi.advanceTimersByTime(50));
    expect(FakeES.instances).toHaveLength(2);
    rerender({ url: null });
    expect(FakeES.instances[1]!.closed).toBe(true);
    expect(result.current.status).toBe("idle");
    unmount();
  });
});
