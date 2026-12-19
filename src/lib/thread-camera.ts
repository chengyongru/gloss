/**
 * Ported directly from nanobot's `ThreadCameraController` (`thread-camera.ts`):
 * Cubic-out rAF scroll interpolation that retargets smoothly as streamed content
 * grows and immediately yields control if the user scrolls manually.
 */
const NAVIGATION_DURATION_MS = 220;
const REDUCED_NAVIGATION_DURATION_MS = 80;
const SETTLE_DISTANCE_PX = 0.5;

export interface CameraViewport {
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

export class ThreadCameraController {
  private readonly getViewport: () => CameraViewport | null;
  private frameId: number | null = null;
  private phase: "idle" | "following" = "idle";
  private target = 0;
  private lastTimestamp: number | null = null;
  private deadline = 0;
  private lastScrollTop: number | null = null;
  private lastViewport: CameraViewport | null = null;

  constructor(getViewport: () => CameraViewport | null) {
    this.getViewport = getViewport;
  }

  private scrollDelta(viewport: CameraViewport): number {
    if (viewport !== this.lastViewport || this.lastScrollTop === null) return 0;
    const max = Math.max(0, viewport.scrollHeight - viewport.clientHeight);
    return viewport.scrollTop - Math.min(this.lastScrollTop, max);
  }

  observeScroll(): number {
    const viewport = this.getViewport();
    if (!viewport) return 0;
    const delta = this.scrollDelta(viewport);
    this.lastScrollTop = viewport.scrollTop;
    this.lastViewport = viewport;
    return delta;
  }

  reset(): void {
    this.cancel();
    this.lastScrollTop = null;
  }

  isFollowing(): boolean {
    return this.phase === "following";
  }

  navigateTo(top: number): void {
    const viewport = this.getViewport();
    if (!viewport) return;
    const current = viewport.scrollTop;
    this.target = Math.max(0, top);

    if (this.phase === "following") {
      // Smoothly retarget in-flight animation without resetting velocity.
      this.deadline =
        performance.now() +
        (prefersReducedMotion() ? REDUCED_NAVIGATION_DURATION_MS : NAVIGATION_DURATION_MS);
      return;
    }
    if (Math.abs(this.target - current) <= SETTLE_DISTANCE_PX) {
      this.write(viewport, this.target);
      return;
    }

    this.lastScrollTop = current;
    this.lastViewport = viewport;
    this.phase = "following";
    this.lastTimestamp = performance.now();
    this.deadline =
      this.lastTimestamp +
      (prefersReducedMotion() ? REDUCED_NAVIGATION_DURATION_MS : NAVIGATION_DURATION_MS);
    this.frameId = window.requestAnimationFrame(this.advance);
  }

  cancel(): void {
    if (this.frameId !== null) {
      window.cancelAnimationFrame(this.frameId);
      this.frameId = null;
    }
    this.phase = "idle";
    this.lastTimestamp = null;
  }

  private readonly advance = (timestamp: number): void => {
    this.frameId = null;
    const viewport = this.getViewport();
    if (!viewport || this.phase !== "following") {
      this.cancel();
      return;
    }

    // Immediately yield to manual user scroll without fighting the wheel/trackpad.
    if (Math.abs(this.scrollDelta(viewport)) > SETTLE_DISTANCE_PX) {
      this.cancel();
      return;
    }

    const previousTimestamp = this.lastTimestamp ?? timestamp;
    const remainingMs = Math.max(0, this.deadline - timestamp);
    if (remainingMs === 0) {
      this.write(viewport, this.target);
      this.cancel();
      return;
    }

    const previousRemainingMs = Math.max(remainingMs, this.deadline - previousTimestamp);
    const remainingFraction = (remainingMs / previousRemainingMs) ** 3;
    const current = viewport.scrollTop;
    this.write(viewport, this.target + (current - this.target) * remainingFraction);
    this.lastTimestamp = timestamp;
    this.frameId = window.requestAnimationFrame(this.advance);
  };

  private write(viewport: CameraViewport, top: number): void {
    viewport.scrollTop = top;
    this.lastScrollTop = viewport.scrollTop;
    this.lastViewport = viewport;
  }
}
