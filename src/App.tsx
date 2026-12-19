import { useCallback, useEffect, useRef, useState, type MouseEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import "./App.css";
import {
  CardHeader,
  HistoryPanel,
  ProfilePanel,
  SettingsPanel,
  SignInPanel,
} from "./components/Panels";
import { ResultPanel } from "./components/ResultPanel";
import { Toolbar } from "./components/Toolbar";
import { useStreamBatch } from "./hooks/useStreamBatch";
import { useLiquidGlass } from "./lib/liquid-glass";
import {
  DEFAULT_SETTINGS,
  DEMO_PROFILE,
  DEMO_SESSION,
  FALLBACK_MODEL_CATALOG,
  isTauri,
  type Action,
  type AgentEvent,
  type AuthStatus,
  type LearnerProfile,
  type Mode,
  type ModelCatalogSnapshot,
  type OverlayState,
  type Selection,
  type Session,
  type SessionSummary,
  type SettingsSaveState,
  type SettingsValue,
} from "./types";
import { errorMessage, settingsEqual, validateProxy } from "./utils/text";

function App() {
  const [mode, setMode] = useState<Mode>(isTauri ? "toolbar" : "card");
  const [selection, setSelection] = useState<Selection | null>(
    isTauri ? null : { text: DEMO_SESSION.selectedText },
  );
  const [captureError, setCaptureError] = useState<string | null>(null);
  const [session, setSession] = useState<Session | null>(isTauri ? null : DEMO_SESSION);
  const [streamText, setStreamText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [auth, setAuth] = useState<AuthStatus>(
    isTauri ? { status: "signed_out" } : { status: "connected", expiresAtMs: Date.now() + 3_600_000 },
  );
  const [activeAction, setActiveAction] = useState<Action>("understand");
  const [history, setHistory] = useState<SessionSummary[]>([]);
  const [settings, setSettings] = useState<SettingsValue>(DEFAULT_SETTINGS);
  const [draftSettings, setDraftSettings] = useState<SettingsValue>(DEFAULT_SETTINGS);
  const [settingsSaveState, setSettingsSaveState] = useState<SettingsSaveState>({ status: "idle" });
  const [modelCatalog, setModelCatalog] = useState<ModelCatalogSnapshot>(FALLBACK_MODEL_CATALOG);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [profile, setProfile] = useState<LearnerProfile | null>(isTauri ? null : DEMO_PROFILE);
  const [profileLoading, setProfileLoading] = useState(false);
  const [profileError, setProfileError] = useState<string | null>(null);
  const [notice, setNotice] = useState("");
  const [toast, setToast] = useState("");
  const [cachedActions, setCachedActions] = useState<ReadonlySet<Action>>(() => new Set());

  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const authRef = useRef(auth);
  authRef.current = auth;
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const navStackRef = useRef<Mode[]>([]);

  const activeSessionIdRef = useRef<string | null>(isTauri ? null : DEMO_SESSION.sessionId);
  const activeAttemptIdRef = useRef<string | null>(null);
  const completedSessionIdRef = useRef<string | null>(null);
  const pendingActionRef = useRef<{ action: Action; text?: string } | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const settingsSaveGeneration = useRef(0);
  const cardRef = useRef<HTMLElement | null>(null);

  // Ported from nanobot's useStreamBatch: 50ms rAF-synced cadence eliminates stream jitter.
  const onFlushStreamChunks = useCallback((chunks: string[]) => {
    const combined = chunks.join("");
    if (combined) {
      setStreamText((current) => current + combined);
    }
  }, []);
  const { enqueue: enqueueStreamDelta, drain: drainStreamDeltas } =
    useStreamBatch<string>(onFlushStreamChunks);

  useLiquidGlass(cardRef, { rim: "diagonal", refract: false, enabled: mode !== "toolbar" });

  // Instant 0ms tab cache keyed by source text so flipping Read <-> Write is instantaneous.
  const tabCacheSourceRef = useRef<string>(isTauri ? "" : DEMO_SESSION.selectedText);
  const tabCacheRef = useRef<Map<Action, Session>>(
    isTauri ? new Map() : new Map([[DEMO_SESSION.action, DEMO_SESSION]]),
  );

  const syncCachedActionBadges = useCallback(() => {
    setCachedActions(new Set(tabCacheRef.current.keys()));
  }, []);

  const resetTabCache = useCallback((sourceText: string) => {
    tabCacheSourceRef.current = sourceText;
    tabCacheRef.current = new Map();
    setCachedActions(new Set());
  }, []);

  const cacheSession = useCallback(
    (next: Session) => {
      if (tabCacheSourceRef.current !== next.selectedText) {
        tabCacheSourceRef.current = next.selectedText;
        tabCacheRef.current = new Map();
      }
      tabCacheRef.current.set(next.action, next);
      syncCachedActionBadges();
    },
    [syncCachedActionBadges],
  );

  const clearPendingDelta = useCallback(() => {
    drainStreamDeltas();
  }, [drainStreamDeltas]);

  const showToast = useCallback((message: string) => {
    if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
    setToast(message);
    toastTimerRef.current = window.setTimeout(() => {
      setToast("");
      toastTimerRef.current = null;
    }, 1500);
  }, []);

  const loadModelCatalog = useCallback((refresh = false) => {
    if (!isTauri) return;
    setModelsLoading(true);
    invoke<ModelCatalogSnapshot>("list_models", { refresh })
      .then((snapshot) => {
        setModelCatalog(snapshot);
      })
      .catch(() => undefined)
      .finally(() => {
        setModelsLoading(false);
      });
  }, []);

  const pushMode = useCallback((next: Mode) => {
    const current = modeRef.current;
    if (current !== next) {
      navStackRef.current.push(current);
      if (navStackRef.current.length > 8) navStackRef.current.shift();
    }
    setMode(next);
  }, []);

  const runAction = useCallback(
    async (action: Action, customText?: string, forceFresh = false) => {
      setActiveAction(action);
      setError(null);

      const resolvedText = (customText ?? selection?.text ?? session?.selectedText ?? "").trim();
      if (resolvedText && resolvedText !== selection?.text) {
        setSelection((prev) => ({
          text: resolvedText,
          anchor: prev?.anchor,
          editability: prev?.editability,
          sourceApp: prev?.sourceApp,
        }));
      }

      if (authRef.current.status !== "connected") {
        pendingActionRef.current = { action, text: resolvedText || undefined };
        pushMode("signin");
        if (isTauri) await invoke("expand_overlay").catch(() => undefined);
        return;
      }

      if (
        !forceFresh &&
        resolvedText &&
        tabCacheSourceRef.current === resolvedText &&
        tabCacheRef.current.has(action)
      ) {
        const cached = tabCacheRef.current.get(action)!;
        clearPendingDelta();
        activeSessionIdRef.current = cached.sessionId;
        activeAttemptIdRef.current = null;
        completedSessionIdRef.current = cached.sessionId;
        setSession(cached);
        setStreamText("");
        setBusy(false);
        setError(null);
        setMode("card");
        if (isTauri) {
          invoke("cancel_stream").catch(() => undefined);
          invoke("load_history", { sessionId: cached.sessionId }).catch(() => undefined);
        }
        return;
      }

      clearPendingDelta();
      pendingActionRef.current = null;
      completedSessionIdRef.current = null;
      activeAttemptIdRef.current = null;
      if (resolvedText && tabCacheSourceRef.current !== resolvedText) {
        resetTabCache(resolvedText);
      }

      setMode("card");
      setSession(null);
      setStreamText("");
      setBusy(true);

      if (!isTauri) {
        setBusy(false);
        const demo: Session = {
          ...DEMO_SESSION,
          sessionId: `preview-${action}`,
          action,
          selectedText: resolvedText || DEMO_SESSION.selectedText,
        };
        activeSessionIdRef.current = demo.sessionId;
        setSession(demo);
        cacheSession(demo);
        return;
      }

      try {
        const created = await invoke<Session>("start_action", {
          action,
          text: resolvedText || null,
        });
        activeSessionIdRef.current = created.sessionId;
        if (completedSessionIdRef.current !== created.sessionId) {
          setSession(created);
        }
      } catch (cause) {
        setBusy(false);
        setError(errorMessage(cause));
      }
    },
    [
      cacheSession,
      clearPendingDelta,
      pushMode,
      resetTabCache,
      selection?.text,
      session?.selectedText,
    ],
  );

  const runActionRef = useRef(runAction);
  runActionRef.current = runAction;

  useEffect(() => {
    if (!isTauri) return;
    const unlisteners: UnlistenFn[] = [];
    let cancelled = false;

    Promise.all([
      listen<OverlayState>("overlay-state", ({ payload }) => {
        clearPendingDelta();
        activeSessionIdRef.current = null;
        activeAttemptIdRef.current = null;
        completedSessionIdRef.current = null;
        pendingActionRef.current = null;
        navStackRef.current = [];
        setBusy(false);
        setStreamText("");
        setError(null);
        setNotice("");

        if (payload.status === "ready") {
          // 0-Decision Instant Open: immediately stream using smart inferred action!
          setSelection(payload.selection);
          setCaptureError(null);
          setSession(null);
          resetTabCache(payload.selection.text);
          void runActionRef.current(payload.inferredAction, payload.selection.text, true);
        } else if (payload.status === "capture_error") {
          setSelection(null);
          setCaptureError(payload.message);
          setSession(null);
          resetTabCache("");
          setMode("toolbar");
        } else {
          setSelection(null);
          setCaptureError(null);
          setSession(null);
          resetTabCache("");
          setMode("toolbar");
        }
      }),

      listen<AgentEvent>("agent-event", ({ payload }) => {
        if (payload.type === "started") {
          activeSessionIdRef.current = payload.sessionId;
          activeAttemptIdRef.current = payload.attemptId;
          completedSessionIdRef.current = null;
          clearPendingDelta();
          setBusy(true);
          setError(null);
          setStreamText("");
          return;
        }

        if (
          activeSessionIdRef.current &&
          payload.sessionId !== activeSessionIdRef.current
        ) {
          return;
        }
        if (
          activeAttemptIdRef.current &&
          payload.attemptId !== activeAttemptIdRef.current
        ) {
          return;
        }

        if (payload.type === "delta") {
          enqueueStreamDelta(payload.delta);
        } else if (payload.type === "completed") {
          clearPendingDelta();
          completedSessionIdRef.current = payload.sessionId;
          activeSessionIdRef.current = payload.sessionId;
          setSession(payload.session);
          cacheSession(payload.session);
          setStreamText("");
          setBusy(false);
          setError(null);
        } else if (payload.type === "failed") {
          clearPendingDelta();
          setStreamText(payload.partial);
          setBusy(false);
          setError(payload.message);
        }
      }),

      listen<AuthStatus>("auth-status", ({ payload }) => {
        setAuth(payload);
        if (payload.status === "connected") {
          setError(null);
          setNotice("Connected to ChatGPT");
          loadModelCatalog(true);
          const pending = pendingActionRef.current;
          pendingActionRef.current = null;
          if (pending) {
            void runActionRef.current(pending.action, pending.text, true);
          } else if (modeRef.current === "signin") {
            setMode("toolbar");
            invoke("collapse_overlay").catch(() => undefined);
          }
        } else if (payload.status === "error") {
          setNotice("");
          setError(payload.message);
        }
      }),

      listen("show-settings", () => {
        invoke<SettingsValue>("get_settings")
          .then((value) => {
            if (cancelled) return;
            setSettings(value);
            setDraftSettings(value);
          })
          .catch(() => undefined);
        setSettingsSaveState({ status: "idle" });
        setError(null);
        loadModelCatalog(false);
        pushMode("settings");
      }),
    ]).then((values) =>
      cancelled ? values.forEach((unlisten) => unlisten()) : unlisteners.push(...values),
    );

    invoke<OverlayState>("get_overlay_state")
      .then((state) => {
        if (cancelled) return;
        if (state.status === "ready") setSelection(state.selection);
        else if (state.status === "capture_error") setCaptureError(state.message);
      })
      .catch(() => undefined);
    invoke<AuthStatus>("get_auth_status")
      .then((value) => {
        if (!cancelled) setAuth(value);
      })
      .catch(() => undefined);
    invoke<SettingsValue>("get_settings")
      .then((value) => {
        if (cancelled) return;
        setSettings(value);
        setDraftSettings(value);
      })
      .catch(() => undefined);

    return () => {
      cancelled = true;
      clearPendingDelta();
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [cacheSession, clearPendingDelta, enqueueStreamDelta, loadModelCatalog, pushMode, resetTabCache]);

  // Apply theme to document root (both data-theme and .dark class matching nanobot's tokens)
  useEffect(() => {
    const activeTheme = mode === "settings" ? draftSettings.theme : settings.theme;
    document.documentElement.dataset.theme = activeTheme;
    const syncDarkClass = () => {
      const isDark =
        activeTheme === "dark" ||
        (activeTheme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
      document.documentElement.classList.toggle("dark", isDark);
      if (isTauri) {
        invoke("sync_window_theme", { dark: isDark }).catch(() => undefined);
      }
    };
    syncDarkClass();
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    media.addEventListener("change", syncDarkClass);
    return () => media.removeEventListener("change", syncDarkClass);
  }, [draftSettings.theme, mode, settings.theme]);

  // Auto-save settings
  useEffect(() => {
    const generation = ++settingsSaveGeneration.current;
    if (settingsEqual(draftSettings, settings)) return;
    const requested = { ...draftSettings };
    const proxyChanged = requested.proxyUrl !== settings.proxyUrl;
    const delay = proxyChanged ? 450 : 0;

    const timer = window.setTimeout(() => {
      const proxyError = validateProxy(requested.proxyUrl);
      const toPersist = proxyError ? { ...requested, proxyUrl: settings.proxyUrl } : requested;

      if (proxyError && settingsEqual(toPersist, settings)) {
        if (generation === settingsSaveGeneration.current) {
          setSettingsSaveState({ status: "error", message: proxyError });
        }
        return;
      }

      setSettingsSaveState({ status: "saving" });
      if (!isTauri) {
        setSettings(toPersist);
        setSettingsSaveState(
          proxyError ? { status: "error", message: proxyError } : { status: "saved" },
        );
        return;
      }

      invoke<SettingsValue>("update_settings", { settings: toPersist })
        .then((saved) => {
          if (generation !== settingsSaveGeneration.current) return;
          setSettings(saved);
          if (!proxyError) {
            setDraftSettings((current) => (settingsEqual(current, requested) ? saved : current));
            setSettingsSaveState({ status: "saved" });
          } else {
            setSettingsSaveState({ status: "error", message: proxyError });
          }
        })
        .catch((cause) => {
          if (generation === settingsSaveGeneration.current) {
            setSettingsSaveState({ status: "error", message: errorMessage(cause) });
          }
        });
    }, delay);

    return () => window.clearTimeout(timer);
  }, [draftSettings, settings]);

  // Allow native right-click Copy/Paste inside inputs and on selected text
  useEffect(() => {
    const handleContextMenu = (event: globalThis.MouseEvent) => {
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea")) return;
      const sel = window.getSelection();
      if (sel && !sel.isCollapsed && sel.toString().trim().length > 0) return;
      event.preventDefault();
    };
    window.addEventListener("contextmenu", handleContextMenu);
    return () => window.removeEventListener("contextmenu", handleContextMenu);
  }, []);

  const close = useCallback(() => {
    clearPendingDelta();
    if (isTauri) invoke("hide_overlay").catch(() => undefined);
  }, [clearPendingDelta]);

  const goBack = useCallback(() => {
    const previous = navStackRef.current.pop();
    if (previous && previous !== modeRef.current) {
      if (previous === "toolbar") {
        setMode("toolbar");
        if (isTauri) invoke("collapse_overlay").catch(() => undefined);
      } else {
        setMode(previous);
      }
      return;
    }
    if (modeRef.current === "profile") {
      setMode("settings");
    } else if (session) {
      setMode("card");
    } else {
      close();
    }
  }, [close, session]);

  const handleSwitchAction = useCallback(
    (next: Action) => {
      if (next === (session?.action ?? activeAction) && (session || busy)) return;
      void runAction(next);
    },
    [activeAction, busy, runAction, session],
  );

  // Global keyboard: Escape steps back or hides; Tab in Card flips 懂 <-> 写 instantaneously!
  useEffect(() => {
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.key === "Escape") {
        if (
          mode === "profile" ||
          mode === "settings" ||
          mode === "history" ||
          mode === "signin"
        ) {
          event.preventDefault();
          goBack();
        } else {
          event.preventDefault();
          close();
        }
        return;
      }

      const activeEl = document.activeElement;
      const inInput =
        activeEl instanceof HTMLInputElement || activeEl instanceof HTMLTextAreaElement;

      if (mode === "card" && event.key === "Tab" && !inInput && !event.ctrlKey && !event.altKey) {
        event.preventDefault();
        const current = session?.action ?? activeAction;
        handleSwitchAction(current === "understand" ? "write" : "understand");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeAction, close, goBack, handleSwitchAction, mode, session?.action]);

  async function signIn() {
    setError(null);
    try {
      const result = await invoke<{ authorizationUrl: string }>("start_oauth_login");
      await openUrl(result.authorizationUrl);
      setNotice("Complete sign-in in your browser");
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }

  async function signOut() {
    try {
      await invoke("logout_oauth");
      setAuth({ status: "signed_out" });
      setNotice("Signed out");
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }

  const submitQuestion = useCallback(
    async (content: string) => {
      const clean = content.trim();
      if (!clean || busy) return;
      clearPendingDelta();
      completedSessionIdRef.current = null;
      setBusy(true);
      setError(null);
      setStreamText("");
      try {
        const updated = await invoke<Session>("submit_follow_up", { content: clean });
        activeSessionIdRef.current = updated.sessionId;
        if (completedSessionIdRef.current !== updated.sessionId) {
          setSession(updated);
        }
      } catch (cause) {
        setBusy(false);
        setError(errorMessage(cause));
      }
    },
    [busy, clearPendingDelta],
  );

  const requestBreakdown = useCallback(async () => {
    if (busy) return;
    clearPendingDelta();
    completedSessionIdRef.current = null;
    setBusy(true);
    setError(null);
    setStreamText("");
    try {
      const updated = await invoke<Session>("request_breakdown");
      activeSessionIdRef.current = updated.sessionId;
      if (completedSessionIdRef.current !== updated.sessionId) {
        setSession(updated);
      }
    } catch (cause) {
      setBusy(false);
      setError(errorMessage(cause));
    }
  }, [busy, clearPendingDelta]);

  const explainSelection = useCallback(
    async (selectedText: string) => {
      if (busy) return;
      clearPendingDelta();
      completedSessionIdRef.current = null;
      setBusy(true);
      setError(null);
      setStreamText("");
      try {
        const updated = await invoke<Session>("explain_selection", { selectedText });
        activeSessionIdRef.current = updated.sessionId;
        if (completedSessionIdRef.current !== updated.sessionId) {
          setSession(updated);
        }
      } catch (cause) {
        setBusy(false);
        setError(errorMessage(cause));
      }
    },
    [busy, clearPendingDelta],
  );

  const markGotIt = useCallback(
    async (selectedText: string) => {
      if (busy) return;
      setError(null);
      try {
        await invoke("mark_got_it", { selectedText });
        showToast("Saved to profile");
      } catch (cause) {
        setError(errorMessage(cause));
        throw cause;
      }
    },
    [busy, showToast],
  );

  const retry = useCallback(async () => {
    clearPendingDelta();
    completedSessionIdRef.current = null;
    setBusy(true);
    setError(null);
    setStreamText("");
    try {
      const updated = await invoke<Session>("retry_turn");
      activeSessionIdRef.current = updated.sessionId;
      if (completedSessionIdRef.current !== updated.sessionId) {
        setSession(updated);
      }
    } catch (cause) {
      setBusy(false);
      setError(errorMessage(cause));
    }
  }, [clearPendingDelta]);

  const editSource = useCallback(
    (nextText: string) => {
      const targetAction = session?.action ?? activeAction;
      resetTabCache(nextText);
      void runAction(targetAction, nextText, true);
    },
    [activeAction, resetTabCache, runAction, session?.action],
  );

  const showHistory = useCallback(async () => {
    pushMode("history");
    setError(null);
    if (isTauri) {
      await invoke("expand_overlay").catch((cause) => setError(errorMessage(cause)));
      try {
        setHistory(await invoke<SessionSummary[]>("list_history"));
      } catch (cause) {
        setError(errorMessage(cause));
      }
    }
  }, [pushMode]);

  const openHistory = useCallback(
    async (sessionId: string) => {
      clearPendingDelta();
      setBusy(false);
      setStreamText("");
      setError(null);
      try {
        const value = await invoke<Session>("load_history", { sessionId });
        activeSessionIdRef.current = value.sessionId;
        activeAttemptIdRef.current = null;
        completedSessionIdRef.current = value.sessionId;
        setSession(value);
        setActiveAction(value.action);
        setSelection({ text: value.selectedText });
        resetTabCache(value.selectedText);
        cacheSession(value);
        navStackRef.current = [];
        setMode("card");
      } catch (cause) {
        setError(errorMessage(cause));
      }
    },
    [cacheSession, clearPendingDelta, resetTabCache],
  );

  const removeHistory = useCallback(async (event: MouseEvent, sessionId: string) => {
    event.stopPropagation();
    try {
      await invoke("delete_history", { sessionId });
      setHistory((items) => items.filter((item) => item.sessionId !== sessionId));
    } catch (cause) {
      setError(errorMessage(cause));
    }
  }, []);

  const showSettings = useCallback(() => {
    setDraftSettings(settingsRef.current);
    setSettingsSaveState({ status: "idle" });
    setError(null);
    loadModelCatalog(false);
    pushMode("settings");
    if (isTauri) {
      invoke("expand_overlay").catch(() => undefined);
    }
  }, [loadModelCatalog, pushMode]);

  const showSettingsFromToolbar = useCallback(async () => {
    setDraftSettings(settingsRef.current);
    setSettingsSaveState({ status: "idle" });
    setError(null);
    loadModelCatalog(false);
    pushMode("settings");
    if (isTauri) {
      await invoke("show_settings", { emitEvent: false }).catch((cause) =>
        setError(errorMessage(cause)),
      );
    }
  }, [loadModelCatalog, pushMode]);

  const showProfile = useCallback(async () => {
    pushMode("profile");
    setProfileError(null);
    if (!isTauri) {
      setProfile(DEMO_PROFILE);
      return;
    }
    setProfileLoading(true);
    try {
      setProfile(await invoke<LearnerProfile>("get_learner_profile"));
    } catch (cause) {
      setProfileError(errorMessage(cause));
    } finally {
      setProfileLoading(false);
    }
  }, [pushMode]);

  return (
    <main className={`shell ${mode === "toolbar" ? "is-toolbar" : "is-card"}`} aria-label="Gloss">
      {mode === "toolbar" ? (
        <Toolbar
          selection={selection}
          error={captureError}
          onSubmit={(action, text) => void runAction(action, text, true)}
          onHistory={showHistory}
          onSettings={showSettingsFromToolbar}
          onClose={close}
        />
      ) : (
        <section
          ref={cardRef}
          className={`card liquid-glass-modal mode-${mode}`}
          aria-label="Gloss"
        >
          <CardHeader
            mode={mode}
            action={session?.action ?? activeAction}
            busy={busy}
            cachedActions={cachedActions}
            onSwitchAction={handleSwitchAction}
            onBack={goBack}
            onHistory={showHistory}
            onSettings={showSettings}
            onClose={close}
          />
          {mode === "signin" && <SignInPanel onSignIn={signIn} error={error} notice={notice} />}
          {mode === "history" && (
            <HistoryPanel
              items={history}
              error={error}
              onOpen={openHistory}
              onDelete={removeHistory}
            />
          )}
          {mode === "settings" && (
            <SettingsPanel
              value={draftSettings}
              auth={auth}
              error={error}
              saveState={settingsSaveState}
              modelCatalog={modelCatalog}
              modelsLoading={modelsLoading}
              onRefreshModels={() => loadModelCatalog(true)}
              onChange={setDraftSettings}
              onProfile={showProfile}
              onSignIn={signIn}
              onSignOut={signOut}
            />
          )}
          {mode === "profile" && (
            <ProfilePanel value={profile} loading={profileLoading} error={profileError} />
          )}
          {mode === "card" && (
            <ResultPanel
              session={session}
              activeAction={activeAction}
              selection={selection}
              streamText={streamText}
              busy={busy}
              error={error}
              copyAndClose={settings.copyAndClose}
              onQuestionSubmit={submitQuestion}
              onBreakdown={requestBreakdown}
              onExplainSelection={explainSelection}
              onGotIt={markGotIt}
              onRetry={retry}
              onEditSource={editSource}
              onCopyFeedback={showToast}
              onClose={close}
            />
          )}
          {toast && (
            <div className="toast-card" role="status" aria-live="polite">
              {toast}
            </div>
          )}
          <div className="sr-status" role="status" aria-live="polite">
            {notice || (busy ? "Gloss 正在处理" : error ?? "")}
          </div>
        </section>
      )}
    </main>
  );
}

export default App;
