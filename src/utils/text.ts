import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { MouseEvent } from "react";
import {
  ACTION_OPTIONS,
  PROFILE_DIMENSIONS,
  isTauri,
  type Action,
  type CefrLevel,
  type ProfileDimensionName,
  type SettingsValue,
} from "../types";

const timeFormatter = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});
const profileDateFormatter = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
});

export function errorMessage(cause: unknown): string {
  return typeof cause === "string"
    ? cause
    : cause instanceof Error
      ? cause.message
      : "Something went wrong. Please retry.";
}

export function actionOption(action: Action) {
  return ACTION_OPTIONS.find((option) => option.value === action) ?? ACTION_OPTIONS[0];
}

export function inferActionFromText(text: string): Action {
  const cjk = (text.match(/[\u4e00-\u9fff\u3400-\u4dbf]/g) ?? []).length;
  const latin = (text.match(/[a-zA-Z]/g) ?? []).length;
  if (cjk >= 2 || (cjk > 0 && cjk * 3 >= latin)) {
    return "write";
  }
  return "understand";
}

export function settingsEqual(left: SettingsValue, right: SettingsValue) {
  return (
    left.shortcut === right.shortcut &&
    left.theme === right.theme &&
    left.proxyUrl === right.proxyUrl &&
    left.launchAtStartup === right.launchAtStartup &&
    left.copyAndClose === right.copyAndClose &&
    left.model === right.model
  );
}

export function formatTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : timeFormatter.format(date);
}

export function formatProfileDate(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : profileDateFormatter.format(date);
}

export function cefrLabel(level: CefrLevel) {
  return level === "insufficient_evidence" ? "Pending" : level;
}

export function cefrDescription(level: CefrLevel) {
  const descriptions: Record<CefrLevel, string> = {
    A1: "Beginner",
    A2: "Elementary",
    B1: "Intermediate",
    B2: "Upper Intermediate",
    C1: "Advanced",
    C2: "Proficient",
    insufficient_evidence: "Insufficient evidence",
  };
  return descriptions[level];
}

export function confidenceLabel(confidence: number) {
  return `${Math.round(confidence * 100)}% confidence`;
}

export function conversationLabel(count: number) {
  return `${count} ${count === 1 ? "session" : "sessions"}`;
}

export function profileDimensionLabel(dimension: ProfileDimensionName) {
  return PROFILE_DIMENSIONS.find((item) => item.value === dimension)?.label ?? dimension;
}

export function displayShortcut(value: string) {
  const names: Record<string, string> = {
    ctrl: "Ctrl",
    alt: "Alt",
    shift: "Shift",
    super: "Win",
  };
  return value
    .split("+")
    .map((part) => names[part] ?? part.toUpperCase())
    .join(" + ");
}

export function normalizeShortcutKey(code: string, key: string): string {
  if (/^Key([A-Z])$/.test(code)) return code.slice(3).toLowerCase();
  if (/^Digit([0-9])$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code.toLowerCase();

  const codeMap: Record<string, string> = {
    Space: "space",
    Backquote: "`",
    Minus: "-",
    Equal: "=",
    BracketLeft: "[",
    BracketRight: "]",
    Backslash: "\\",
    Semicolon: ";",
    Quote: "'",
    Comma: ",",
    Period: ".",
    Slash: "/",
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "left",
    ArrowRight: "right",
    Enter: "enter",
    Backspace: "backspace",
    Delete: "delete",
    Home: "home",
    End: "end",
    PageUp: "pageup",
    PageDown: "pagedown",
  };
  if (codeMap[code]) return codeMap[code];

  if (key === " ") return "space";
  if (key.length === 1 && /[a-z0-9]/i.test(key)) return key.toLowerCase();
  return "";
}

export function validateProxy(value: string) {
  const raw = value.trim();
  if (!raw) return "";
  try {
    const url = new URL(raw.includes("://") ? raw : `http://${raw}`);
    if (!["http:", "https:", "socks5:", "socks5h:"].includes(url.protocol)) {
      return "Use http, https, socks5, or socks5h.";
    }
    if (!url.hostname) return "Enter a proxy host or IP address.";
    if ((url.pathname && url.pathname !== "/") || url.search || url.hash) {
      return "Proxy URL cannot include a path, query, or fragment.";
    }
    return "";
  } catch {
    return "Enter a valid proxy address, e.g. 127.0.0.1:23458.";
  }
}

export function startWindowDrag(event: MouseEvent<HTMLElement>) {
  if (!isTauri || event.button !== 0) return;
  const target = event.target as Element;
  if (
    target.closest(
      "button, input, select, textarea, a, [role='button'], [role='tab'], [data-no-drag]",
    )
  ) {
    return;
  }
  event.preventDefault();
  getCurrentWindow().startDragging().catch(() => undefined);
}

export async function copyToClipboard(text: string): Promise<void> {
  if (!text) return;
  if (isTauri) {
    await invoke("copy_text", { text });
    return;
  }
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  throw new Error("Clipboard is unavailable.");
}

export async function replaceSelectionInPlace(text: string): Promise<void> {
  if (!text) return;
  if (isTauri) {
    await invoke("replace_selection", { text });
    return;
  }
  await copyToClipboard(text);
}

function extractSection(markdown: string, headingPattern: RegExp): string | null {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  let start = -1;
  for (let i = 0; i < lines.length; i += 1) {
    if (headingPattern.test(lines[i].trim())) {
      start = i + 1;
      break;
    }
  }
  if (start === -1) return null;
  let end = lines.length;
  for (let i = start; i < lines.length; i += 1) {
    if (/^#{1,3}\s+/.test(lines[i].trim()) || /^-{3,}$/.test(lines[i].trim())) {
      end = i;
      break;
    }
  }
  const body = lines.slice(start, end).join("\n").trim();
  return body || null;
}

function extractBeforeNotes(markdown: string): string | null {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = lines[i].trim();
    if (/^-{3,}$/.test(trimmed) || /^#{1,3}\s*(key\s+changes|notes|changes)/i.test(trimmed)) {
      const head = lines.slice(0, i).join("\n").trim();
      return head || null;
    }
  }
  return null;
}

export function stripLightMarkdown(text: string): string {
  return text
    .replace(/^>\s?/gm, "")
    .replace(/\*\*(.+?)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .trim();
}

export type SmartCopyPayload = {
  primary: string;
  primaryLabel: string;
  full: string;
  hasSeparateFull: boolean;
};

/**
 * Extracts ONLY the clean paste-ready output:
 * - Write: extracts text above `---` / `## Key changes` (or legacy `## Natural English`),
 *   so Copy/Replace never includes explanatory bullet notes.
 * - Read: strips trailing `> 语气：...` nuance whisper so Copy gives the clean translation only.
 */
export function buildSmartCopy(action: Action | undefined, markdown: string): SmartCopyPayload {
  const full = markdown.trim();
  if (!full) {
    return { primary: "", primaryLabel: "Copy", full: "", hasSeparateFull: false };
  }

  if (action === "write") {
    const legacyNatural = extractSection(
      full,
      /^#{1,3}\s*(natural\s+english|corrected\s+version)/i,
    );
    if (legacyNatural) {
      const clean = stripLightMarkdown(legacyNatural);
      return {
        primary: clean,
        primaryLabel: "Copy",
        full,
        hasSeparateFull: clean !== full,
      };
    }

    const beforeNotes = extractBeforeNotes(full);
    if (beforeNotes) {
      const clean = stripLightMarkdown(beforeNotes);
      return {
        primary: clean,
        primaryLabel: "Copy",
        full,
        hasSeparateFull: clean !== full,
      };
    }

    const clean = stripLightMarkdown(full);
    return { primary: clean, primaryLabel: "Copy", full, hasSeparateFull: false };
  }

  // Read mode: strip trailing `> 语气：...` nuance whisper so Copy gives clean translation only
  const legacyQuick = extractSection(full, /^#{1,3}\s*quick\s+read/i);
  if (legacyQuick) {
    const clean = stripLightMarkdown(legacyQuick);
    return {
      primary: clean,
      primaryLabel: "Copy",
      full,
      hasSeparateFull: clean !== full,
    };
  }

  const withoutToneNote = full
    .replace(/\r\n/g, "\n")
    .split("\n")
    .filter((line) => !/^>\s*语气[：:]/.test(line.trim()))
    .join("\n")
    .trim();
  const clean = stripLightMarkdown(withoutToneNote || full);
  return {
    primary: clean,
    primaryLabel: "Copy",
    full,
    hasSeparateFull: clean !== full,
  };
}

export function isPredominantlyChinese(text: string): boolean {
  const cjk = (text.match(/[\u4e00-\u9fff]/g) ?? []).length;
  const latin = (text.match(/[a-zA-Z]/g) ?? []).length;
  return cjk > latin;
}

export function speakText(text: string, onEnd?: () => void): boolean {
  if (!text.trim() || typeof window === "undefined" || !("speechSynthesis" in window)) {
    return false;
  }
  try {
    window.speechSynthesis.cancel();
    const utterance = new SpeechSynthesisUtterance(text);
    utterance.lang = isPredominantlyChinese(text) ? "zh-CN" : "en-US";
    utterance.rate = 0.98;
    if (onEnd) {
      utterance.onend = onEnd;
      utterance.onerror = onEnd;
    }
    window.speechSynthesis.speak(utterance);
    return true;
  } catch {
    return false;
  }
}

export function stopSpeaking() {
  if (typeof window !== "undefined" && "speechSynthesis" in window) {
    try {
      window.speechSynthesis.cancel();
    } catch {
      // Ignore synthesis cancel failures.
    }
  }
}
