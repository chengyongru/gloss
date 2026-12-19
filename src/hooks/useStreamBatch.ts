import { useCallback, useEffect, useRef } from "react";

/**
 * Ported directly from nanobot's `useStreamBatch.ts`:
 * Batches high-frequency SSE token deltas into 50ms rAF-aligned display updates
 * so Markdown parsing and layout stay smooth without frame jitter or input starvation,
 * while draining synchronously at semantic boundaries (completed / failed / cancel).
 */
const VISIBLE_FLUSH_INTERVAL_MS = 50;
const BACKGROUND_FLUSH_INTERVAL_MS = 400;

export function useStreamBatch<Event>(onFlush: (events: Event[]) => void) {
  const onFlushRef = useRef(onFlush);
  onFlushRef.current = onFlush;

  const pending = useRef<Event[]>([]);
  const frame = useRef<number | null>(null);
  const timer = useRef<number | null>(null);
  const lastFlush = useRef(0);

  const take = useCallback(() => {
    const events = pending.current;
    pending.current = [];
    return events;
  }, []);

  const cancelScheduled = useCallback(() => {
    if (frame.current !== null) {
      window.cancelAnimationFrame(frame.current);
      frame.current = null;
    }
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
  }, []);

  const drain = useCallback(() => {
    cancelScheduled();
    lastFlush.current = 0;
    return take();
  }, [cancelScheduled, take]);

  const schedule = useCallback(function schedule() {
    if (frame.current !== null || timer.current !== null) return;
    if (document.visibilityState === "hidden") {
      timer.current = window.setTimeout(() => {
        timer.current = null;
        const events = take();
        if (events.length > 0) {
          lastFlush.current = performance.now();
          onFlushRef.current(events);
        }
      }, BACKGROUND_FLUSH_INTERVAL_MS);
      return;
    }

    const elapsed = performance.now() - lastFlush.current;
    const delay = lastFlush.current === 0 ? 0 : VISIBLE_FLUSH_INTERVAL_MS - elapsed;
    if (delay > 0) {
      timer.current = window.setTimeout(() => {
        timer.current = null;
        schedule();
      }, delay);
      return;
    }

    frame.current = window.requestAnimationFrame(() => {
      frame.current = null;
      const events = take();
      if (events.length === 0) return;
      lastFlush.current = performance.now();
      onFlushRef.current(events);
    });
  }, [take]);

  const enqueue = useCallback(
    (event: Event) => {
      pending.current.push(event);
      schedule();
    },
    [schedule],
  );

  const flush = useCallback(() => {
    const events = drain();
    if (events.length > 0) onFlushRef.current(events);
  }, [drain]);

  useEffect(() => {
    const onVisibilityChange = () => {
      if (pending.current.length === 0) return;
      if (document.visibilityState === "visible") {
        flush();
      } else {
        cancelScheduled();
        schedule();
      }
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
      cancelScheduled();
    };
  }, [cancelScheduled, flush, schedule]);

  return { enqueue, drain, flush };
}
