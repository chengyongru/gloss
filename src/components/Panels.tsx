import {
  memo,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import {
  ArrowLeft,
  Check,
  ChevronDown,
  ChevronRight,
  Clock3,
  LogIn,
  LogOut,
  RefreshCw,
  Settings,
  Trash2,
  UserRound,
  X,
} from "lucide-react";
import glossLogo from "../assets/gloss-logo.png";
import { useLiquidGlass } from "../lib/liquid-glass";
import {
  ACTION_OPTIONS,
  PROFILE_DIMENSIONS,
  type Action,
  type AuthStatus,
  type CodexModelInfo,
  type LearnerProfile,
  type Mode,
  type ModelCatalogSnapshot,
  type SessionSummary,
  type SettingsSaveState,
  type SettingsValue,
  type Theme,
} from "../types";
import {
  actionOption,
  cefrDescription,
  cefrLabel,
  confidenceLabel,
  conversationLabel,
  displayShortcut,
  formatProfileDate,
  formatTime,
  normalizeShortcutKey,
  profileDimensionLabel,
  startWindowDrag,
  validateProxy,
} from "../utils/text";
import { SegmentedControl } from "./SegmentedControl";
import { ActionIcon } from "./Toolbar";

type CardHeaderProps = {
  mode: Mode;
  action: Action;
  busy: boolean;
  cachedActions: ReadonlySet<Action>;
  onSwitchAction: (action: Action) => void;
  onBack: () => void;
  onHistory: () => void;
  onSettings: () => void;
  onClose: () => void;
};

export const CardHeader = memo(function CardHeader({
  mode,
  action,
  busy,
  cachedActions,
  onSwitchAction,
  onBack,
  onHistory,
  onSettings,
  onClose,
}: CardHeaderProps) {
  const title =
    mode === "history"
      ? "History"
      : mode === "settings"
        ? "Settings"
        : mode === "profile"
          ? "Learner Profile"
          : mode === "signin"
            ? "Connect"
            : actionOption(action).label;

  const modeOptions = useMemo(
    () =>
      ACTION_OPTIONS.map((option) => ({
        value: option.value,
        ariaLabel: option.label,
        title: option.description,
        label: (
          <span className="mode-tab-inner">
            <ActionIcon action={option.value} size={12.5} />
            <span>{option.label}</span>
            {cachedActions.has(option.value) && option.value !== action && (
              <i className="cache-dot" aria-hidden="true" />
            )}
          </span>
        ),
      })),
    [action, cachedActions],
  );

  return (
    <header className="card-header" onMouseDown={startWindowDrag}>
      {mode === "card" ? (
        <>
          <div className="header-left-compact">
            <span className="brand-glyph-static" aria-hidden="true">
              <img src={glossLogo} alt="" />
            </span>

            <SegmentedControl
              value={action}
              options={modeOptions}
              onChange={onSwitchAction}
              ariaLabel="Switch mode"
              mode="tabs"
              className="header-segmented"
            />
          </div>

          <div className="header-actions">
            <button
              className="icon-button icon-action compact"
              type="button"
              aria-label="History"
              title="History"
              onClick={onHistory}
            >
              <Clock3 size={14.5} />
            </button>
            <button
              className="icon-button icon-action compact"
              type="button"
              aria-label="Settings"
              title="Settings"
              onClick={onSettings}
            >
              <Settings size={14.5} />
            </button>
            <button
              className="icon-button icon-action compact"
              type="button"
              aria-label="Close"
              title="Close (Esc)"
              onClick={onClose}
            >
              <X size={14.5} />
            </button>
          </div>
          {busy && <span className="header-busy-bar" aria-hidden="true" />}
        </>
      ) : (
        <>
          <div className="header-title">
            <button
              className="icon-button icon-action"
              type="button"
              aria-label="Back"
              onClick={onBack}
            >
              <ArrowLeft size={15.5} />
            </button>
            <div>
              <strong>{title}</strong>
            </div>
          </div>
          <div className="header-actions">
            <button
              className="icon-button icon-action"
              type="button"
              aria-label="Close"
              onClick={onClose}
            >
              <X size={15.5} />
            </button>
          </div>
        </>
      )}
    </header>
  );
});

export function SignInPanel({
  onSignIn,
  error,
  notice,
}: {
  onSignIn: () => void;
  error: string | null;
  notice: string;
}) {
  return (
    <div className="center-panel">
      <div className="connect-mark">
        <LogIn size={22} />
      </div>
      <h1>Connect ChatGPT</h1>
      <p>Sign in with your ChatGPT account. Credentials stay local on this machine.</p>
      <button className="primary-button wide" type="button" onClick={onSignIn}>
        Continue with ChatGPT <ChevronRight size={16} />
      </button>
      {(error || notice) && (
        <p className={error ? "panel-error" : "panel-notice"}>{error || notice}</p>
      )}
      <small>Text is only sent when you explicitly invoke Gloss.</small>
    </div>
  );
}

export const HistoryPanel = memo(function HistoryPanel({
  items,
  error,
  onOpen,
  onDelete,
}: {
  items: SessionSummary[];
  error: string | null;
  onOpen: (id: string) => void;
  onDelete: (event: MouseEvent, id: string) => void;
}) {
  return (
    <div className="panel-scroll history-panel">
      <p className="panel-intro">Stored locally on this device.</p>
      {error && <p className="panel-error">{error}</p>}
      {!error && items.length === 0 && (
        <div className="empty-state">
          <Clock3 size={22} />
          <strong>No history yet</strong>
          <p>Recent translations and rewrites will appear here.</p>
        </div>
      )}
      <div className="history-list">
        {items.map((item) => (
          <div className="history-item settings-hover" key={item.sessionId}>
            <button
              className="history-open"
              type="button"
              onClick={() => onOpen(item.sessionId)}
            >
              <span className="history-icon">
                <ActionIcon action={item.action} size={14.5} />
              </span>
              <span className="history-copy">
                <strong>{item.preview}</strong>
                <small>
                  {formatTime(item.updatedAt)} · {actionOption(item.action).label}
                </small>
              </span>
            </button>
            <button
              className="history-delete icon-action"
              type="button"
              aria-label="Delete session"
              onClick={(event) => onDelete(event, item.sessionId)}
            >
              <Trash2 size={14} />
            </button>
          </div>
        ))}
      </div>
    </div>
  );
});

export const ProfilePanel = memo(function ProfilePanel({
  value,
  loading,
  error,
}: {
  value: LearnerProfile | null;
  loading: boolean;
  error: string | null;
}) {
  if (loading) {
    return (
      <div className="panel-scroll profile-panel">
        <div className="empty-state">
          <UserRound size={22} />
          <strong>Loading profile…</strong>
        </div>
      </div>
    );
  }
  if (error) {
    return (
      <div className="panel-scroll profile-panel">
        <div className="empty-state">
          <UserRound size={22} />
          <strong>Unable to load profile</strong>
          <p>{error}</p>
        </div>
      </div>
    );
  }
  if (!value || value.conversationsObserved === 0) {
    return (
      <div className="panel-scroll profile-panel">
        <div className="empty-state">
          <UserRound size={22} />
          <strong>No profile signals yet</strong>
          <p>Use Breakdown, Ask, or Got it on passages to build your CEFR profile automatically.</p>
        </div>
      </div>
    );
  }

  const dimensions = new Map(value.dimensions.map((dimension) => [dimension.dimension, dimension]));
  const levelAvailable = value.overall.level !== "insufficient_evidence";

  return (
    <div className="panel-scroll profile-panel">
      <section className="profile-summary nb-surface" aria-labelledby="profile-overall-heading">
        <div className="profile-overview">
          <span
            className={`profile-level${levelAvailable ? "" : " is-pending"}`}
            aria-hidden="true"
          >
            {levelAvailable ? value.overall.level : "--"}
          </span>
          <div className="profile-overall-copy">
            <span id="profile-overall-heading">Estimated Level</span>
            <strong>{cefrDescription(value.overall.level)}</strong>
          </div>
        </div>
        <p>{value.overall.rationale}</p>
        <div className="profile-meta">
          <span>{confidenceLabel(value.overall.confidence)}</span>
          <span>{conversationLabel(value.conversationsObserved)}</span>
          <span>Updated {formatProfileDate(value.updatedAt)}</span>
        </div>
      </section>

      <section className="profile-section" aria-labelledby="profile-skills-heading">
        <h2 id="profile-skills-heading">Dimensions</h2>
        <div className="profile-dimensions">
          {PROFILE_DIMENSIONS.map(({ value: dimensionName, label }) => {
            const estimate = dimensions.get(dimensionName);
            return (
              <article className="profile-dimension nb-surface" key={dimensionName}>
                <div className="profile-dimension-heading">
                  <strong>{label}</strong>
                  <span>{estimate ? cefrLabel(estimate.level) : "Pending"}</span>
                </div>
                {estimate && (
                  <>
                    <small>{confidenceLabel(estimate.confidence)}</small>
                    <p>{estimate.evidence}</p>
                  </>
                )}
              </article>
            );
          })}
        </div>
      </section>

      {value.recentObservations.length > 0 && (
        <section className="profile-section" aria-labelledby="profile-evidence-heading">
          <h2 id="profile-evidence-heading">Recent Observations</h2>
          <div className="profile-observations">
            {value.recentObservations.slice(0, 8).map((observation, index) => (
              <article
                className="profile-observation nb-surface"
                key={`${observation.dimension}-${observation.lastSeenAt}-${index}`}
              >
                <div className="profile-observation-meta">
                  <span>{profileDimensionLabel(observation.dimension)}</span>
                  <span>{cefrLabel(observation.cefrLevel)}</span>
                </div>
                <strong>{observation.descriptor}</strong>
                <p>{observation.evidence}</p>
                <small>
                  {observation.evidenceCount} {observation.evidenceCount === 1 ? "signal" : "signals"} · {formatProfileDate(observation.lastSeenAt)}
                </small>
              </article>
            ))}
          </div>
        </section>
      )}
    </div>
  );
});

const THEME_OPTIONS: ReadonlyArray<{ value: Theme; label: string }> = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

function ThemePicker({ value, onChange }: { value: Theme; onChange: (theme: Theme) => void }) {
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(() =>
    Math.max(0, THEME_OPTIONS.findIndex((option) => option.value === value)),
  );
  const rootRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const selectedIndex = Math.max(
    0,
    THEME_OPTIONS.findIndex((option) => option.value === value),
  );
  const selected = THEME_OPTIONS[selectedIndex];

  useLiquidGlass(menuRef, { rim: "diagonal", refract: true, enabled: open });

  useEffect(() => {
    if (!open) return;
    const frame = window.requestAnimationFrame(() => optionRefs.current[activeIndex]?.focus());
    const closeOnOutsideClick = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", closeOnOutsideClick);
    return () => {
      window.cancelAnimationFrame(frame);
      document.removeEventListener("pointerdown", closeOnOutsideClick);
    };
  }, [open, activeIndex]);

  function openPicker(index: number) {
    setActiveIndex(index);
    setOpen(true);
  }
  function closePicker(restoreFocus = false) {
    setOpen(false);
    if (restoreFocus) window.requestAnimationFrame(() => triggerRef.current?.focus());
  }
  function choose(index: number) {
    onChange(THEME_OPTIONS[index].value);
    closePicker(true);
  }
  function move(next: number) {
    const index = (next + THEME_OPTIONS.length) % THEME_OPTIONS.length;
    setActiveIndex(index);
    optionRefs.current[index]?.focus();
  }
  function handleTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      closePicker(true);
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      openPicker(event.key === "ArrowUp" ? THEME_OPTIONS.length - 1 : selectedIndex);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (open) closePicker(true);
      else openPicker(selectedIndex);
    }
  }
  function handleOptionKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      move(index + 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      move(index - 1);
    } else if (event.key === "Home") {
      event.preventDefault();
      move(0);
    } else if (event.key === "End") {
      event.preventDefault();
      move(THEME_OPTIONS.length - 1);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closePicker(true);
    } else if (event.key === "Tab") {
      closePicker(false);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      choose(index);
    }
  }

  return (
    <div ref={rootRef} className={`theme-picker${open ? " is-open" : ""}`}>
      <button
        ref={triggerRef}
        type="button"
        className="theme-trigger quiet-control"
        aria-labelledby="theme-label"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls="theme-options"
        onClick={() => (open ? closePicker(false) : openPicker(selectedIndex))}
        onKeyDown={handleTriggerKeyDown}
      >
        <span>{selected.label}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      {open && (
        <div
          ref={menuRef}
          id="theme-options"
          className="theme-options liquid-glass-panel"
          role="listbox"
          aria-labelledby="theme-label"
        >
          {THEME_OPTIONS.map((option, index) => (
            <button
              key={option.value}
              ref={(node) => {
                optionRefs.current[index] = node;
              }}
              type="button"
              role="option"
              className="theme-option glass-item"
              aria-selected={option.value === value}
              onClick={() => choose(index)}
              onKeyDown={(event) => handleOptionKeyDown(event, index)}
            >
              <span>{option.label}</span>
              <Check size={13} aria-hidden="true" />
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ModelPicker({
  value,
  catalog,
  loading,
  onChange,
  onRefresh,
}: {
  value: string;
  catalog: ModelCatalogSnapshot;
  loading: boolean;
  onChange: (modelId: string) => void;
  onRefresh: () => void;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const options = useMemo<CodexModelInfo[]>(() => {
    const list = catalog.models;
    const activeId = value || catalog.activeModel;
    if (activeId && !list.some((item) => item.id.toLowerCase() === activeId.toLowerCase())) {
      return [
        {
          id: activeId,
          label: activeId,
          description: "Configured model",
          reasoningEfforts: [],
          supportsUltrafast: false,
        },
        ...list,
      ];
    }
    return list;
  }, [catalog.activeModel, catalog.models, value]);

  const activeId = value || catalog.activeModel;
  const selectedIndex = Math.max(
    0,
    options.findIndex((item) => item.id.toLowerCase() === activeId.toLowerCase()),
  );
  const selected = options[selectedIndex];
  const [activeIndex, setActiveIndex] = useState(selectedIndex);

  useLiquidGlass(menuRef, { rim: "diagonal", refract: true, enabled: open });

  useEffect(() => {
    if (!open) return;
    const frame = window.requestAnimationFrame(() => optionRefs.current[activeIndex]?.focus());
    const closeOnOutsideClick = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", closeOnOutsideClick);
    return () => {
      window.cancelAnimationFrame(frame);
      document.removeEventListener("pointerdown", closeOnOutsideClick);
    };
  }, [open, activeIndex]);

  function openPicker(index: number) {
    setActiveIndex(index);
    setOpen(true);
  }
  function closePicker(restoreFocus = false) {
    setOpen(false);
    if (restoreFocus) window.requestAnimationFrame(() => triggerRef.current?.focus());
  }
  function choose(index: number) {
    const picked = options[index];
    if (picked) onChange(picked.id);
    closePicker(true);
  }
  function move(next: number) {
    if (options.length === 0) return;
    const index = (next + options.length) % options.length;
    setActiveIndex(index);
    optionRefs.current[index]?.focus();
  }
  function handleTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      closePicker(true);
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      openPicker(event.key === "ArrowUp" ? Math.max(0, options.length - 1) : selectedIndex);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (open) closePicker(true);
      else openPicker(selectedIndex);
    }
  }
  function handleOptionKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      move(index + 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      move(index - 1);
    } else if (event.key === "Home") {
      event.preventDefault();
      move(0);
    } else if (event.key === "End") {
      event.preventDefault();
      move(options.length - 1);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closePicker(true);
    } else if (event.key === "Tab") {
      closePicker(false);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      choose(index);
    }
  }

  return (
    <div ref={rootRef} className={`model-picker${open ? " is-open" : ""}`}>
      <div className="model-picker-controls">
        <button
          type="button"
          className={`icon-button icon-action compact model-refresh-btn${loading ? " is-spinning" : ""}`}
          title={
            catalog.source === "live"
              ? "Synced from ChatGPT account. Click to refresh."
              : "Refresh available models from ChatGPT"
          }
          aria-label="Refresh models"
          disabled={loading}
          onClick={onRefresh}
        >
          <RefreshCw size={12.5} aria-hidden="true" />
        </button>
        <button
          ref={triggerRef}
          type="button"
          className="theme-trigger model-trigger quiet-control"
          aria-labelledby="model-label"
          aria-haspopup="listbox"
          aria-expanded={open}
          aria-controls="model-options"
          onClick={() => (open ? closePicker(false) : openPicker(selectedIndex))}
          onKeyDown={handleTriggerKeyDown}
        >
          <span className="model-trigger-label">{selected?.label ?? activeId}</span>
          <ChevronDown size={14} aria-hidden="true" />
        </button>
      </div>
      {open && (
        <div
          ref={menuRef}
          id="model-options"
          className="theme-options model-options liquid-glass-panel"
          role="listbox"
          aria-labelledby="model-label"
        >
          {options.map((option, index) => {
            const isSelected = option.id.toLowerCase() === activeId.toLowerCase();
            return (
              <button
                key={option.id}
                ref={(node) => {
                  optionRefs.current[index] = node;
                }}
                type="button"
                role="option"
                className="theme-option model-option glass-item"
                aria-selected={isSelected}
                onClick={() => choose(index)}
                onKeyDown={(event) => handleOptionKeyDown(event, index)}
              >
                <span className="model-option-copy">
                  <strong>{option.label}</strong>
                  <small>{option.description || option.id}</small>
                </span>
                <Check size={13} aria-hidden="true" />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

type SettingsProps = {
  value: SettingsValue;
  auth: AuthStatus;
  error: string | null;
  saveState: SettingsSaveState;
  modelCatalog: ModelCatalogSnapshot;
  modelsLoading: boolean;
  onRefreshModels: () => void;
  onChange: (value: SettingsValue) => void;
  onProfile: () => void;
  onSignIn: () => void;
  onSignOut: () => void;
};

export const SettingsPanel = memo(function SettingsPanel({
  value,
  auth,
  error,
  saveState,
  modelCatalog,
  modelsLoading,
  onRefreshModels,
  onChange,
  onProfile,
  onSignIn,
  onSignOut,
}: SettingsProps) {
  function recordShortcut(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Tab") return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      event.currentTarget.blur();
      return;
    }
    event.preventDefault();
    if (["Control", "Alt", "Shift", "Meta"].includes(event.key)) return;
    const modifiers = [
      event.ctrlKey && "ctrl",
      event.altKey && "alt",
      event.shiftKey && "shift",
      event.metaKey && "super",
    ].filter(Boolean);
    const key = normalizeShortcutKey(event.code, event.key);
    if (modifiers.length && key) {
      onChange({ ...value, shortcut: [...modifiers, key].join("+") });
    }
  }

  const connectionLabel =
    auth.status === "connected" ? "Connected" : auth.status === "error" ? "Error" : "Signed out";
  const proxyError = saveState.status === "error" ? validateProxy(value.proxyUrl) : "";

  return (
    <div className="panel-scroll settings-panel">
      <div className="settings-fields">
        <div className="setting-field setting-field-inline account-setting nb-surface">
          <span className="account-copy">
            <strong className="setting-label">ChatGPT</strong>
            <span className={`connection-status is-${auth.status}`}>
              <i aria-hidden="true" />
              {connectionLabel}
            </span>
          </span>
          <button
            className="text-button quiet-control"
            type="button"
            onClick={auth.status === "connected" ? onSignOut : onSignIn}
          >
            {auth.status === "connected" ? (
              <>
                <LogOut size={14} /> Sign out
              </>
            ) : (
              <>
                <LogIn size={14} /> Sign in
              </>
            )}
          </button>
        </div>

        <button
          className="profile-setting-link nb-surface settings-hover"
          type="button"
          onClick={onProfile}
        >
          <span className="setting-copy-stack">
            <strong className="setting-label">Learner Profile</strong>
            <small>CEFR estimate & recent observations</small>
          </span>
          <ChevronRight size={15} aria-hidden="true" />
        </button>

        <div className="setting-field setting-field-inline model-setting-row">
          <span className="setting-copy-stack">
            <strong className="setting-label" id="model-label">
              Model
            </strong>
            <small>
              {modelCatalog.source === "live" ? "Live from ChatGPT account" : "Default catalog"}
            </small>
          </span>
          <ModelPicker
            value={value.model}
            catalog={modelCatalog}
            loading={modelsLoading}
            onChange={(model) => onChange({ ...value, model })}
            onRefresh={onRefreshModels}
          />
        </div>

        <label className="setting-field" htmlFor="shortcut">
          <strong className="setting-label">Shortcut</strong>
          <input
            id="shortcut"
            className="shortcut-input"
            value={displayShortcut(value.shortcut)}
            onKeyDown={recordShortcut}
            onChange={() => undefined}
          />
        </label>

        <label className="setting-field setting-field-inline toggle-setting">
          <span className="setting-copy-stack">
            <strong className="setting-label">Close after copy</strong>
            <small>Dismiss card automatically on Copy or Enter</small>
          </span>
          <input
            className="toggle-input"
            type="checkbox"
            checked={value.copyAndClose}
            onChange={(event) => onChange({ ...value, copyAndClose: event.currentTarget.checked })}
          />
        </label>

        <label className="setting-field setting-field-inline toggle-setting">
          <strong className="setting-label">Launch at login</strong>
          <input
            className="toggle-input"
            type="checkbox"
            checked={value.launchAtStartup}
            onChange={(event) =>
              onChange({ ...value, launchAtStartup: event.currentTarget.checked })
            }
          />
        </label>

        <div className="setting-field setting-field-inline theme-setting-row">
          <strong className="setting-label" id="theme-label">
            Appearance
          </strong>
          <ThemePicker
            value={value.theme}
            onChange={(theme) => onChange({ ...value, theme })}
          />
        </div>

        <label className="setting-field" htmlFor="proxy-url">
          <strong className="setting-label">Proxy</strong>
          <input
            id="proxy-url"
            name="proxy"
            className="network-input"
            type="text"
            inputMode="url"
            autoComplete="off"
            spellCheck={false}
            placeholder="127.0.0.1:23458"
            value={value.proxyUrl}
            onChange={(event) => onChange({ ...value, proxyUrl: event.target.value })}
            aria-invalid={proxyError ? true : undefined}
            aria-describedby={proxyError ? "proxy-error" : undefined}
          />
          {proxyError && (
            <small id="proxy-error" className="field-error">
              {proxyError}
            </small>
          )}
        </label>
      </div>

      <div className="settings-save-status" role="status" aria-live="polite">
        {saveState.status === "saving" ? (
          <span className="is-saving">
            <i aria-hidden="true" />
            Saving…
          </span>
        ) : saveState.status === "saved" ? (
          <span>
            <Check size={13} aria-hidden="true" />
            Saved
          </span>
        ) : saveState.status === "error" ? (
          <span className="is-error">{saveState.message}</span>
        ) : null}
      </div>
      {error && <p className="panel-error">{error}</p>}
    </div>
  );
});
