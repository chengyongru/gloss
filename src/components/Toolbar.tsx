import { memo, useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  ArrowRight,
  BookOpen,
  Clock3,
  PenLine,
  Settings,
  X,
} from "lucide-react";
import glossLogo from "../assets/gloss-logo.png";
import { useLiquidGlass } from "../lib/liquid-glass";
import { type Action, type Selection } from "../types";
import { inferActionFromText, startWindowDrag } from "../utils/text";

export function ActionIcon({ action, size }: { action: Action; size: number }) {
  if (action === "write") return <PenLine size={size} aria-hidden="true" />;
  return <BookOpen size={size} aria-hidden="true" />;
}

type ToolbarProps = {
  selection: Selection | null;
  error: string | null;
  onSubmit: (action: Action, text: string) => void;
  onHistory: () => void;
  onSettings: () => void;
  onClose: () => void;
};

/**
 * Quick Input Capsule: appears when Gloss is opened without selected text
 * (e.g. tray click or capture failure). Auto-infers Read vs Write as you type;
 * press Tab to switch, Enter to run immediately.
 */
export const Toolbar = memo(function Toolbar({
  selection,
  error,
  onSubmit,
  onHistory,
  onSettings,
  onClose,
}: ToolbarProps) {
  const [draft, setDraft] = useState(selection?.text ?? "");
  const [manualAction, setManualAction] = useState<Action | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const capsuleRef = useRef<HTMLElement | null>(null);

  useLiquidGlass(capsuleRef, { rim: "along", refract: false });

  const cleanText = draft.trim();
  const activeAction: Action = manualAction ?? inferActionFromText(cleanText);

  useEffect(() => {
    setDraft(selection?.text ?? "");
    setManualAction(null);
    const frame = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [selection?.text, error]);

  function handleKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Tab") {
      event.preventDefault();
      setManualAction((prev) => {
        const current = prev ?? inferActionFromText(draft.trim());
        return current === "understand" ? "write" : "understand";
      });
    } else if (event.key === "Enter" && cleanText) {
      event.preventDefault();
      onSubmit(activeAction, cleanText);
    }
  }

  return (
    <div className="toolbar-frame">
      <section
        ref={capsuleRef}
        className="toolbar liquid-glass-capsule"
        aria-label="Gloss Quick Input"
        onMouseDown={startWindowDrag}
      >
        <span className="toolbar-logo" aria-hidden="true">
          <img src={glossLogo} alt="" />
        </span>

        <input
          ref={inputRef}
          className={`toolbar-quick-input${error ? " has-error" : ""}`}
          type="text"
          value={draft}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={handleKeyDown}
          placeholder={error ? error : "Type or paste text…"}
          aria-label="Enter text to read or rewrite"
          autoComplete="off"
        />

        <button
          type="button"
          className="toolbar-mode-badge glass-control"
          title="Switch Read / Write (Tab)"
          onClick={() =>
            setManualAction((prev) => {
              const current = prev ?? inferActionFromText(cleanText);
              return current === "understand" ? "write" : "understand";
            })
          }
        >
          <ActionIcon action={activeAction} size={12.5} />
          <span>{activeAction === "understand" ? "Read" : "Write"}</span>
        </button>

        {cleanText && (
          <button
            type="button"
            className="toolbar-go-btn"
            aria-label="Run"
            title="Run (Enter)"
            onClick={() => onSubmit(activeAction, cleanText)}
          >
            <ArrowRight size={14} />
          </button>
        )}

        <div className="toolbar-util">
          <button
            className="icon-button icon-action compact"
            type="button"
            aria-label="History"
            title="History"
            onClick={onHistory}
          >
            <Clock3 size={14} />
          </button>
          <button
            className="icon-button icon-action compact"
            type="button"
            aria-label="Settings"
            title="Settings"
            onClick={onSettings}
          >
            <Settings size={14} />
          </button>
          <button
            className="icon-button icon-action compact"
            type="button"
            aria-label="Close"
            title="Close (Esc)"
            onClick={onClose}
          >
            <X size={14} />
          </button>
        </div>
      </section>
    </div>
  );
});
