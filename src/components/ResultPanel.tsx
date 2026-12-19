import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import {
  ArrowUp,
  Check,
  Copy,
  CornerDownLeft,
  FileText,
  MessageCircle,
  MessageCircleQuestion,
  Pencil,
  RefreshCw,
  Sparkles,
  Volume2,
  VolumeX,
} from "lucide-react";
import { invoke } from "@tauri-apps/api/core";
import { useLiquidGlass } from "../lib/liquid-glass";
import { ThreadCameraController } from "../lib/thread-camera";
import {
  QUICK_CHIPS,
  isTauri,
  type Action,
  type Message,
  type Selection,
  type Session,
} from "../types";
import {
  buildSmartCopy,
  copyToClipboard,
  replaceSelectionInPlace,
  speakText,
  stopSpeaking,
} from "../utils/text";
import { MarkdownAnswer } from "./MarkdownAnswer";

type ReadingSelection = {
  text: string;
  range: Range;
  left: number;
  top: number;
  placement: "above" | "below";
};

type ResultProps = {
  session: Session | null;
  activeAction: Action;
  selection: Selection | null;
  streamText: string;
  busy: boolean;
  error: string | null;
  copyAndClose: boolean;
  onQuestionSubmit: (content: string) => void;
  onBreakdown: () => void;
  onExplainSelection: (selectedText: string) => void;
  onGotIt: (selectedText: string) => Promise<void>;
  onRetry: () => void;
  onEditSource: (nextText: string) => void;
  onCopyFeedback: (message: string) => void;
  onClose: () => void;
};

const STREAM_END_TOLERANCE = 24;
const SELECTION_POPOVER_HALF_WIDTH = 120;
const STREAM_RESIZE_THROTTLE_MS = 260;
const STREAM_HEADROOM_PX = 44;

export const ResultPanel = memo(function ResultPanel({
  session,
  activeAction,
  selection,
  streamText,
  busy,
  error,
  copyAndClose,
  onQuestionSubmit,
  onBreakdown,
  onExplainSelection,
  onGotIt,
  onRetry,
  onEditSource,
  onCopyFeedback,
  onClose,
}: ResultProps) {
  const scrollElement = useRef<HTMLDivElement | null>(null);
  const contentMeasureRef = useRef<HTMLDivElement | null>(null);
  const footerRef = useRef<HTMLElement | null>(null);
  const followsStream = useRef(true);
  const cameraRef = useRef<ThreadCameraController | null>(null);
  if (cameraRef.current === null) {
    cameraRef.current = new ThreadCameraController(() => scrollElement.current);
  }

  const lastReportedHeight = useRef<number>(0);
  const lastStreamResizeAt = useRef<number>(0);
  const resizeTimerRef = useRef<number | null>(null);
  const popover = useRef<HTMLDivElement | null>(null);
  const composerSurfaceRef = useRef<HTMLFormElement | null>(null);
  const processingHighlights = useRef<Highlight | null>(null);
  const completedHighlights = useRef<Highlight | null>(null);

  const [readingSelection, setReadingSelection] = useState<ReadingSelection | null>(null);
  const [speaking, setSpeaking] = useState(false);
  const [composerOpen, setComposerOpen] = useState(false);
  const [sourceOpen, setSourceOpen] = useState(false);
  const [fadeEdges, setFadeEdges] = useState<{ top: boolean; bottom: boolean }>({
    top: false,
    bottom: false,
  });

  const sourceText = session?.selectedText || selection?.text || "";
  const currentAction = session?.action ?? activeAction;
  const canReplaceInPlace =
    currentAction === "write" && selection?.editability === "editable";

  const messages = useMemo(
    () =>
      session?.messages.filter((message, index) => index > 0 && message.intent !== "got_it") ?? [],
    [session],
  );

  const hasBreakdown = useMemo(
    () => messages.some((message) => message.intent === "breakdown"),
    [messages],
  );

  const lastAssistantText = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i].role === "assistant") return messages[i].content;
    }
    return "";
  }, [messages]);

  const activeAnswerText = streamText || lastAssistantText;
  const hasAnswer = Boolean(activeAnswerText);
  const canUseSelection = hasAnswer && !busy;

  const smartCopy = useMemo(
    () => buildSmartCopy(currentAction, activeAnswerText),
    [currentAction, activeAnswerText],
  );

  useLiquidGlass(popover, { rim: "along", refract: true, enabled: Boolean(readingSelection) });
  useLiquidGlass(composerSurfaceRef, {
    rim: "diagonal",
    refract: false,
    enabled: composerOpen,
  });

  const updateScrollFadeEdges = useCallback(() => {
    const el = scrollElement.current;
    if (!el) return;
    const top = el.scrollTop > 4;
    const bottom = el.scrollHeight - el.clientHeight - el.scrollTop > 6;
    setFadeEdges((prev) => (prev.top === top && prev.bottom === bottom ? prev : { top, bottom }));
  }, []);

  // Reset per-session UI state
  useEffect(() => {
    followsStream.current = true;
    cameraRef.current?.reset();
    stopSpeaking();
    setSpeaking(false);
    setSourceOpen(false);
    setComposerOpen(false);
    lastReportedHeight.current = 0;
    lastStreamResizeAt.current = 0;
  }, [session?.sessionId]);

  useEffect(() => {
    followsStream.current = true;
  }, [messages.length]);

  useEffect(
    () => () => {
      stopSpeaking();
      cameraRef.current?.cancel();
    },
    [],
  );

  // Smooth, non-thrashing Adaptive Card Height:
  // - While streaming (`busy`): NEVER shrink; only grow monotonically when content
  //   approaches the bottom, with +44px headroom and >= 260ms throttle so the OS
  //   window never shakes/bounces line-by-line!
  // - When settled (`!busy`): perform a single clean fit resize so short answers
  //   stay snug without excess whitespace.
  const measureAndSyncHeight = useCallback(
    (mode: "stream" | "settle" | "immediate") => {
      updateScrollFadeEdges();
      if (!isTauri) return;
      const contentEl = contentMeasureRef.current;
      if (!contentEl) return;

      const headerHeight = 46;
      const footerHeight = footerRef.current?.offsetHeight ?? (hasAnswer || error ? 44 : 10);
      const contentHeight = contentEl.scrollHeight;
      const rawDesired = Math.min(
        520,
        Math.max(176, headerHeight + contentHeight + footerHeight + 34),
      );

      const currentReported = lastReportedHeight.current;
      if (mode === "stream") {
        // Seed baseline from current live window viewport so we never shrink mid-stream.
        const liveVisible = Math.max(currentReported, window.innerHeight);
        if (rawDesired <= liveVisible + 4) return;
        const now = performance.now();
        if (now - lastStreamResizeAt.current < STREAM_RESIZE_THROTTLE_MS) return;
        const grown = Math.min(520, rawDesired + STREAM_HEADROOM_PX);
        lastStreamResizeAt.current = now;
        lastReportedHeight.current = grown;
        invoke("resize_card_height", { visibleHeight: grown }).catch(() => undefined);
        return;
      }

      const threshold = mode === "immediate" ? 8 : 16;
      if (currentReported === 0 || Math.abs(rawDesired - currentReported) >= threshold) {
        lastReportedHeight.current = rawDesired;
        invoke("resize_card_height", { visibleHeight: rawDesired }).catch(() => undefined);
      }
    },
    [error, hasAnswer, updateScrollFadeEdges],
  );

  // Observe content height changes with calm throttling during streaming
  useEffect(() => {
    const contentEl = contentMeasureRef.current;
    if (!contentEl || typeof ResizeObserver === "undefined") return;

    const scheduleSync = () => {
      if (resizeTimerRef.current !== null) {
        window.clearTimeout(resizeTimerRef.current);
        resizeTimerRef.current = null;
      }
      if (busy) {
        measureAndSyncHeight("stream");
        // Ensure a trailing check fires if a burst arrives inside the throttle window.
        resizeTimerRef.current = window.setTimeout(() => {
          resizeTimerRef.current = null;
          measureAndSyncHeight("stream");
        }, STREAM_RESIZE_THROTTLE_MS);
      } else {
        resizeTimerRef.current = window.setTimeout(() => {
          resizeTimerRef.current = null;
          measureAndSyncHeight("settle");
        }, 90);
      }
    };

    const observer = new ResizeObserver(scheduleSync);
    observer.observe(contentEl);
    if (footerRef.current) observer.observe(footerRef.current);
    return () => {
      observer.disconnect();
      if (resizeTimerRef.current !== null) {
        window.clearTimeout(resizeTimerRef.current);
        resizeTimerRef.current = null;
      }
    };
  }, [busy, measureAndSyncHeight]);

  // Immediate resize when user explicitly toggles composer drawer or source editor,
  // and one clean settle resize right after streaming finishes.
  useEffect(() => {
    if (busy) return;
    const timer = window.setTimeout(() => {
      measureAndSyncHeight("immediate");
    }, 60);
    return () => window.clearTimeout(timer);
  }, [busy, composerOpen, sourceOpen, hasAnswer, error, measureAndSyncHeight]);

  // Smooth nanobot-style camera scroll:
  // - Initial answer (`messages.length === 0`): let the reader read calmly from top
  //   without yanking scrollTop.
  // - Follow-up / Breakdown (`messages.length > 0`): glide smoothly to the live tail
  //   with cubic-out rAF interpolation, yielding immediately on manual scroll.
  useEffect(() => {
    updateScrollFadeEdges();
    if (!busy || !followsStream.current || messages.length === 0) return;
    const element = scrollElement.current;
    if (!element) return;
    const maxTop = Math.max(0, element.scrollHeight - element.clientHeight);
    if (maxTop > element.scrollTop + 2) {
      cameraRef.current?.navigateTo(maxTop);
    }
  }, [streamText, busy, messages.length, updateScrollFadeEdges]);

  useEffect(() => {
    if (!("highlights" in CSS) || typeof Highlight === "undefined") return;
    const processing = new Highlight();
    const completed = new Highlight();
    processingHighlights.current = processing;
    completedHighlights.current = completed;
    CSS.highlights.set("gloss-got-it-processing", processing);
    CSS.highlights.set("gloss-got-it-completed", completed);
    return () => {
      CSS.highlights.delete("gloss-got-it-processing");
      CSS.highlights.delete("gloss-got-it-completed");
      processingHighlights.current = null;
      completedHighlights.current = null;
    };
  }, []);

  useEffect(() => {
    processingHighlights.current?.clear();
    completedHighlights.current?.clear();
  }, [session?.sessionId]);

  const performPrimaryCopy = useCallback(
    async (text: string, label = "Copied") => {
      if (!text) return;
      try {
        await copyToClipboard(text);
        onCopyFeedback(label);
        if (copyAndClose) {
          window.setTimeout(() => onClose(), 180);
        }
      } catch {
        onCopyFeedback("Copy failed");
      }
    },
    [copyAndClose, onClose, onCopyFeedback],
  );

  const performReplace = useCallback(async () => {
    if (!smartCopy.primary) return;
    try {
      await replaceSelectionInPlace(smartCopy.primary);
    } catch {
      onCopyFeedback("Replace failed");
    }
  }, [onCopyFeedback, smartCopy.primary]);

  // Keyboard-First Contract inside Card (when not typing in an input/textarea):
  // Enter = Replace (if editable Write) or Copy; Ctrl+C (no manual selection) = Copy;
  // D = Breakdown; / = Ask; E = Edit Source; R = Retry; Esc = Collapse drawer first.
  useEffect(() => {
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const activeEl = document.activeElement;
      const inInput =
        activeEl instanceof HTMLInputElement || activeEl instanceof HTMLTextAreaElement;

      if (event.key === "Escape") {
        if (composerOpen) {
          event.preventDefault();
          event.stopImmediatePropagation();
          setComposerOpen(false);
          return;
        }
        if (sourceOpen) {
          event.preventDefault();
          event.stopImmediatePropagation();
          setSourceOpen(false);
          return;
        }
        return;
      }

      if ((event.ctrlKey || event.metaKey) && event.code === "KeyC" && !inInput) {
        const sel = window.getSelection();
        if (!sel || sel.isCollapsed || !sel.toString().trim()) {
          if (smartCopy.primary) {
            event.preventDefault();
            void performPrimaryCopy(smartCopy.primary);
          }
        }
        return;
      }

      if (inInput || event.ctrlKey || event.altKey || event.metaKey) return;

      if (event.key === "Enter" && smartCopy.primary && !busy) {
        event.preventDefault();
        if (canReplaceInPlace) {
          void performReplace();
        } else {
          void performPrimaryCopy(smartCopy.primary);
        }
      } else if (event.key === "/") {
        event.preventDefault();
        setComposerOpen(true);
      } else if (event.key.toLowerCase() === "e" && sourceText && !busy) {
        event.preventDefault();
        setSourceOpen(true);
      } else if (
        event.key.toLowerCase() === "d" &&
        currentAction === "understand" &&
        hasAnswer &&
        !hasBreakdown &&
        !busy
      ) {
        event.preventDefault();
        onBreakdown();
      } else if (event.key.toLowerCase() === "r" && !busy && (hasAnswer || error)) {
        event.preventDefault();
        onRetry();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [
    busy,
    canReplaceInPlace,
    composerOpen,
    currentAction,
    error,
    hasAnswer,
    hasBreakdown,
    onBreakdown,
    onRetry,
    performPrimaryCopy,
    performReplace,
    smartCopy.primary,
    sourceOpen,
    sourceText,
  ]);

  const captureReadingSelection = useCallback(() => {
    if (!canUseSelection) {
      setReadingSelection(null);
      return;
    }
    const current = window.getSelection();
    if (!current || current.isCollapsed || current.rangeCount === 0) {
      setReadingSelection(null);
      return;
    }
    const text = current.toString().trim();
    const range = current.getRangeAt(0);
    const start =
      range.startContainer.nodeType === Node.ELEMENT_NODE
        ? (range.startContainer as Element)
        : range.startContainer.parentElement;
    const end =
      range.endContainer.nodeType === Node.ELEMENT_NODE
        ? (range.endContainer as Element)
        : range.endContainer.parentElement;
    const startSurface = start?.closest(".markdown-answer, .source-strip");
    const endSurface = end?.closest(".markdown-answer, .source-strip");
    if (
      !text ||
      !startSurface ||
      startSurface !== endSurface ||
      !scrollElement.current?.contains(startSurface)
    ) {
      setReadingSelection(null);
      return;
    }
    const rect = range.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) {
      setReadingSelection(null);
      return;
    }
    const placement = rect.top >= 110 ? "above" : "below";
    const rawTop = placement === "above" ? rect.top - 10 : rect.bottom + 10;
    const minTop = 64;
    const maxTop = window.innerHeight - 80;
    setReadingSelection({
      text,
      range: range.cloneRange(),
      left: Math.min(
        window.innerWidth - SELECTION_POPOVER_HALF_WIDTH - 16,
        Math.max(SELECTION_POPOVER_HALF_WIDTH + 16, rect.left + rect.width / 2),
      ),
      top: Math.min(maxTop, Math.max(minTop, rawTop)),
      placement,
    });
  }, [canUseSelection]);

  useEffect(() => {
    if (!canUseSelection) return;
    const onPointerUp = (event: globalThis.PointerEvent) => {
      if (popover.current?.contains(event.target as Node)) return;
      window.requestAnimationFrame(captureReadingSelection);
    };
    document.addEventListener("pointerup", onPointerUp);
    return () => document.removeEventListener("pointerup", onPointerUp);
  }, [canUseSelection, captureReadingSelection]);

  useEffect(() => {
    if (!readingSelection) return;
    const dismiss = (event: globalThis.PointerEvent) => {
      if (!popover.current?.contains(event.target as Node)) setReadingSelection(null);
    };
    const dismissWithEscape = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopImmediatePropagation();
      setReadingSelection(null);
    };
    document.addEventListener("pointerdown", dismiss);
    window.addEventListener("keydown", dismissWithEscape, true);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("keydown", dismissWithEscape, true);
    };
  }, [readingSelection]);

  function handleResultScroll() {
    if (readingSelection) setReadingSelection(null);
    const element = scrollElement.current;
    if (!element) return;
    const userDelta = cameraRef.current?.observeScroll() ?? 0;
    if (userDelta < -1) {
      cameraRef.current?.cancel();
    }
    const distanceFromEnd = element.scrollHeight - element.clientHeight - element.scrollTop;
    followsStream.current = distanceFromEnd <= STREAM_END_TOLERANCE;
    updateScrollFadeEdges();
  }

  function explainReadingSelection() {
    if (!readingSelection) return;
    const selectedText = readingSelection.text;
    setReadingSelection(null);
    window.getSelection()?.removeAllRanges();
    onExplainSelection(selectedText);
  }

  async function copyReadingSelection() {
    if (!readingSelection) return;
    const selectedText = readingSelection.text;
    setReadingSelection(null);
    window.getSelection()?.removeAllRanges();
    try {
      await copyToClipboard(selectedText);
      onCopyFeedback("Copied selection");
    } catch {
      onCopyFeedback("Copy failed");
    }
  }

  async function markReadingSelectionGotIt() {
    if (!readingSelection) return;
    const selectedText = readingSelection.text;
    const range = readingSelection.range.cloneRange();
    setReadingSelection(null);
    window.getSelection()?.removeAllRanges();
    processingHighlights.current?.add(range);
    try {
      await onGotIt(selectedText);
      processingHighlights.current?.delete(range);
      completedHighlights.current?.add(range);
    } catch {
      processingHighlights.current?.delete(range);
    }
  }

  function toggleSpeakAnswer() {
    if (speaking) {
      stopSpeaking();
      setSpeaking(false);
      return;
    }
    const textToSpeak = smartCopy.primary;
    if (!textToSpeak) return;
    setSpeaking(true);
    if (!speakText(textToSpeak, () => setSpeaking(false))) {
      setSpeaking(false);
    }
  }

  const chips = QUICK_CHIPS[currentAction];
  const showFooter = hasAnswer || Boolean(error);

  return (
    <div className="result-stage">
      <div
        className="result-scroll"
        data-fade-top={fadeEdges.top ? "true" : undefined}
        data-fade-bottom={fadeEdges.bottom ? "true" : undefined}
        ref={scrollElement}
        onKeyUp={captureReadingSelection}
        onScroll={handleResultScroll}
      >
        <div ref={contentMeasureRef} className="result-measure">
          {sourceText && (
            <CompactSourceStrip
              text={sourceText}
              open={sourceOpen}
              busy={busy}
              onToggle={setSourceOpen}
              onEdit={onEditSource}
            />
          )}

          {!hasAnswer && busy && <LoadingState action={currentAction} />}

          <div className="conversation">
            {messages.map((message, index) =>
              message.role === "user" ? (
                <UserMessage key={`m-${index}`} message={message} />
              ) : (
                <MarkdownAnswer key={`m-${index}`} content={message.content} />
              ),
            )}
            {streamText && (
              <MarkdownAnswer key={`m-${messages.length}`} content={streamText} streaming />
            )}
          </div>

          {error && (
            <div className="inline-error" role="alert">
              <div>
                <strong>{streamText ? "Interrupted" : "Request failed"}</strong>
                <p>{error}</p>
              </div>
              <button
                className="secondary-button quiet-control"
                type="button"
                onClick={onRetry}
                disabled={busy}
              >
                <RefreshCw size={13.5} /> Retry
              </button>
            </div>
          )}
        </div>
      </div>

      {readingSelection && (
        <div
          ref={popover}
          className={`selection-popover liquid-glass-capsule is-${readingSelection.placement}`}
          role="group"
          aria-label="Selection actions"
          style={{ left: readingSelection.left, top: readingSelection.top }}
          onPointerDown={(event) => event.preventDefault()}
        >
          <button
            className="selection-action glass-item"
            type="button"
            onClick={explainReadingSelection}
          >
            <MessageCircleQuestion size={13.5} aria-hidden="true" /> Explain
          </button>
          <button
            className="selection-action glass-item"
            type="button"
            onClick={markReadingSelectionGotIt}
          >
            <Check size={13.5} aria-hidden="true" /> Got it
          </button>
          <button
            className="selection-action glass-item"
            type="button"
            onClick={copyReadingSelection}
          >
            <Copy size={13} aria-hidden="true" /> Copy
          </button>
        </div>
      )}

      {showFooter && (
        <footer ref={footerRef} className="result-footer">
          {composerOpen && (
            <div className="composer-drawer">
              {!busy && !error && hasAnswer && (
                <div className="quick-chips" role="group" aria-label="Quick follow-ups">
                  {chips.map((chip) => (
                    <button
                      key={chip.label}
                      type="button"
                      className="quick-chip quiet-control"
                      onClick={() => {
                        setComposerOpen(false);
                        onQuestionSubmit(chip.prompt);
                      }}
                    >
                      {chip.label}
                    </button>
                  ))}
                </div>
              )}
              <FollowUpComposer
                formRef={composerSurfaceRef}
                busy={busy}
                onSubmit={(text) => {
                  setComposerOpen(false);
                  onQuestionSubmit(text);
                }}
              />
            </div>
          )}

          <div className="answer-tools">
            <div className="copy-controls">
              {canReplaceInPlace ? (
                <>
                  <button
                    type="button"
                    className="copy-primary-btn glass-control"
                    disabled={!smartCopy.primary || busy}
                    title="Replace selection (Enter)"
                    onClick={() => void performReplace()}
                  >
                    <CornerDownLeft size={13} />
                    <span>Replace</span>
                  </button>
                  <button
                    type="button"
                    className="icon-button icon-action compact"
                    disabled={!smartCopy.primary}
                    title="Copy (Ctrl+C)"
                    aria-label="Copy"
                    onClick={() => void performPrimaryCopy(smartCopy.primary)}
                  >
                    <Copy size={13.5} />
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="copy-primary-btn glass-control"
                  disabled={!smartCopy.primary}
                  title="Copy (Enter / Ctrl+C)"
                  onClick={() => void performPrimaryCopy(smartCopy.primary)}
                >
                  <Copy size={13} />
                  <span>{smartCopy.primaryLabel}</span>
                </button>
              )}

              {smartCopy.hasSeparateFull && (
                <button
                  type="button"
                  className="icon-button icon-action compact"
                  disabled={!smartCopy.full}
                  title="Copy with notes"
                  aria-label="Copy with notes"
                  onClick={() => void performPrimaryCopy(smartCopy.full, "Copied all")}
                >
                  <FileText size={13.5} />
                </button>
              )}

              {currentAction === "understand" && hasAnswer && !hasBreakdown && !busy && !error && (
                <button
                  type="button"
                  className="action-chip-btn quiet-control"
                  title="Key expressions & nuance (D)"
                  onClick={onBreakdown}
                >
                  <Sparkles size={12.5} />
                  <span>Breakdown</span>
                </button>
              )}
            </div>

            <div className="answer-tools-right">
              {smartCopy.primary && (
                <button
                  className={`icon-button icon-action compact${speaking ? " is-active" : ""}`}
                  type="button"
                  title={speaking ? "Stop" : "Speak"}
                  aria-label={speaking ? "Stop speaking" : "Speak"}
                  aria-pressed={speaking}
                  onClick={toggleSpeakAnswer}
                >
                  {speaking ? <VolumeX size={13.5} /> : <Volume2 size={13.5} />}
                </button>
              )}
              <button
                className="icon-button icon-action compact"
                type="button"
                title="Regenerate (R)"
                aria-label="Regenerate"
                disabled={busy}
                onClick={onRetry}
              >
                <RefreshCw size={13} />
              </button>
              <button
                className={`action-chip-btn quiet-control${composerOpen ? " is-open" : ""}`}
                type="button"
                title="Follow up (/)"
                aria-expanded={composerOpen}
                onClick={() => setComposerOpen((v) => !v)}
              >
                <MessageCircle size={12.5} />
                <span>Ask</span>
              </button>
            </div>
          </div>
        </footer>
      )}
    </div>
  );
});

/**
 * Quiet, understated 1-line source quote strip (left hairline, no clunky badge).
 * Click or press E to expand & edit.
 */
const CompactSourceStrip = memo(function CompactSourceStrip({
  text,
  open,
  busy,
  onToggle,
  onEdit,
}: {
  text: string;
  open: boolean;
  busy: boolean;
  onToggle: (next: boolean) => void;
  onEdit: (next: string) => void;
}) {
  const [draft, setDraft] = useState(text);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    setDraft(text);
  }, [text]);

  useEffect(() => {
    if (open) {
      window.requestAnimationFrame(() => {
        textareaRef.current?.focus();
      });
    }
  }, [open]);

  function submitEdit() {
    const clean = draft.trim();
    if (!clean) return;
    onToggle(false);
    if (clean !== text.trim()) {
      onEdit(clean);
    }
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey || !event.shiftKey)) {
      event.preventDefault();
      submitEdit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setDraft(text);
      onToggle(false);
    }
  }

  if (!open) {
    return (
      <button
        type="button"
        className="source-strip-collapsed quiet-control"
        title="Edit source (E)"
        disabled={busy}
        onClick={() => onToggle(true)}
      >
        <span className="source-strip-rule" aria-hidden="true" />
        <span className="source-strip-text">{text}</span>
        <Pencil className="source-strip-edit" size={11.5} aria-hidden="true" />
      </button>
    );
  }

  return (
    <div className="source-strip nb-surface">
      <textarea
        ref={textareaRef}
        rows={3}
        value={draft}
        onChange={(event) => setDraft(event.currentTarget.value)}
        onKeyDown={handleKeyDown}
        aria-label="Edit source text"
      />
      <div className="source-edit-actions">
        <button
          type="button"
          className="mini-text-btn quiet-control"
          onClick={() => {
            setDraft(text);
            onToggle(false);
          }}
        >
          Cancel
        </button>
        <button
          type="button"
          className="mini-primary-btn"
          disabled={!draft.trim() || busy}
          onClick={submitEdit}
        >
          Apply
        </button>
      </div>
    </div>
  );
});

const FollowUpComposer = memo(function FollowUpComposer({
  formRef,
  busy,
  onSubmit,
}: {
  formRef: React.RefObject<HTMLFormElement | null>;
  busy: boolean;
  onSubmit: (content: string) => void;
}) {
  const [question, setQuestion] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const frame = window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, []);

  function handleSubmit(event: FormEvent) {
    event.preventDefault();
    const content = question.trim();
    if (!content || busy) return;
    setQuestion("");
    onSubmit(content);
  }

  return (
    <form ref={formRef} className="follow-up liquid-glass-surface" onSubmit={handleSubmit}>
      <label htmlFor="follow-up" className="sr-only">
        Ask a follow-up
      </label>
      <input
        ref={inputRef}
        id="follow-up"
        value={question}
        onChange={(event) => setQuestion(event.currentTarget.value)}
        placeholder="Ask a follow-up…"
        disabled={busy}
        autoComplete="off"
      />
      <button type="submit" aria-label="Send" disabled={busy || !question.trim()}>
        <ArrowUp size={14.5} strokeWidth={2.25} />
      </button>
    </form>
  );
});

const UserMessage = memo(function UserMessage({ message }: { message: Message }) {
  if (message.intent === "got_it") return null;
  if (message.intent === "breakdown") {
    return (
      <div className="breakdown-divider" aria-label="Breakdown">
        <span>Breakdown</span>
      </div>
    );
  }
  if (!message.intent) return <div className="user-question nb-surface">{message.content}</div>;
  return (
    <div className="user-question nb-surface selection-message">
      <span>
        <MessageCircleQuestion size={13} aria-hidden="true" /> Explain
      </span>
      <q>{message.content}</q>
    </div>
  );
});

function LoadingState({ action }: { action: Action }) {
  const label = action === "write" ? "Polishing…" : "Translating…";
  return (
    <div className="loading-state" aria-label={label}>
      <svg className="loading-ring" width="17" height="17" viewBox="0 0 18 18" aria-hidden="true">
        <circle
          cx="9"
          cy="9"
          r="7"
          fill="none"
          stroke="currentColor"
          strokeOpacity="0.18"
          strokeWidth="1.75"
        />
        <circle
          className="loading-ring-arc"
          cx="9"
          cy="9"
          r="7"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeDasharray="16 28"
        />
      </svg>
      <span className="streaming-text-sheen" data-sheen-text={label}>
        {label}
      </span>
    </div>
  );
}
