export type Action = "understand" | "write";
export type SelectionEditability = "read_only" | "editable" | "unknown";
export type Mode = "toolbar" | "card" | "history" | "settings" | "profile" | "signin";
export type Theme = "system" | "light" | "dark";
export type CefrLevel = "A1" | "A2" | "B1" | "B2" | "C1" | "C2" | "insufficient_evidence";
export type ProfileDimensionName = "reading" | "vocabulary" | "grammar" | "pragmatics";

export type Selection = {
  text: string;
  anchor?: { left: number; top: number; width: number; height: number };
  editability?: SelectionEditability;
  sourceApp?: string;
};

export type OverlayState =
  | { status: "idle" }
  | { status: "ready"; selection: Selection; inferredAction: Action }
  | { status: "capture_error"; message: string };

export type Message = {
  id: string;
  turnId: string;
  role: "user" | "assistant";
  content: string;
  timestamp: string;
  intent?: "explain_selection" | "got_it" | "breakdown";
  attemptId?: string;
};

export type Session = {
  sessionId: string;
  action: Action;
  selectedText: string;
  messages: Message[];
};

export type SessionSummary = {
  sessionId: string;
  action: Action;
  preview: string;
  updatedAt: string;
};

export type SettingsValue = {
  shortcut: string;
  theme: Theme;
  proxyUrl: string;
  launchAtStartup: boolean;
  copyAndClose: boolean;
  model: string;
};

export type CodexModelInfo = {
  id: string;
  label: string;
  description: string;
  reasoningEfforts: string[];
  defaultEffort?: string | null;
  supportsUltrafast: boolean;
};

export type ModelCatalogSnapshot = {
  models: CodexModelInfo[];
  source: "live" | "fallback";
  activeModel: string;
};

export type SettingsSaveState =
  | { status: "idle" | "saving" | "saved" }
  | { status: "error"; message: string };

export type AuthStatus =
  | { status: "signed_out" }
  | { status: "connected"; expiresAtMs: number }
  | { status: "error"; message: string };

export type ProfileEstimate = { level: CefrLevel; confidence: number; rationale: string };
export type ProfileDimension = {
  dimension: ProfileDimensionName;
  level: CefrLevel;
  confidence: number;
  evidence: string;
  updatedAt: string;
};
export type ProfileObservation = {
  dimension: ProfileDimensionName;
  cefrLevel: CefrLevel;
  descriptor: string;
  evidence: string;
  evidenceCount: number;
  firstSeenAt: string;
  lastSeenAt: string;
};
export type LearnerProfile = {
  framework: "CEFR";
  updatedAt: string;
  conversationsObserved: number;
  overall: ProfileEstimate;
  dimensions: ProfileDimension[];
  recentObservations: ProfileObservation[];
};

export type AgentEvent =
  | { type: "started"; sessionId: string; attemptId: string }
  | { type: "delta"; sessionId: string; attemptId: string; delta: string }
  | { type: "completed"; sessionId: string; attemptId: string; session: Session }
  | {
      type: "failed";
      sessionId: string;
      attemptId: string;
      message: string;
      partial: string;
      incomplete: boolean;
    };

export const isTauri = "__TAURI_INTERNALS__" in window;

export const DEFAULT_MODEL = "gpt-6.2-sol";

export const DEFAULT_SETTINGS: SettingsValue = {
  shortcut: "ctrl+alt+shift+t",
  theme: "system",
  proxyUrl: "",
  launchAtStartup: false,
  copyAndClose: true,
  model: DEFAULT_MODEL,
};

export const FALLBACK_MODEL_CATALOG: ModelCatalogSnapshot = {
  source: "fallback",
  activeModel: DEFAULT_MODEL,
  models: [
    {
      id: "gpt-6.2-sol",
      label: "GPT-6.2 Sol",
      description: "Balanced everyday model for writing & nuance.",
      reasoningEfforts: ["none", "low", "medium", "high"],
      defaultEffort: "medium",
      supportsUltrafast: true,
    },
    {
      id: "gpt-6-luna",
      label: "GPT-6 Luna",
      description: "Fast, lightweight model for instant lookups.",
      reasoningEfforts: ["none", "low", "medium", "high"],
      defaultEffort: "low",
      supportsUltrafast: false,
    },
    {
      id: "gpt-6.3-astra",
      label: "GPT-6.3 Astra",
      description: "Highest-intelligence frontier model.",
      reasoningEfforts: ["low", "medium", "high", "xhigh"],
      defaultEffort: "medium",
      supportsUltrafast: false,
    },
  ],
};

export const ACTION_OPTIONS: ReadonlyArray<{
  value: Action;
  label: string;
  description: string;
}> = [
  {
    value: "understand",
    label: "Read",
    description: "Translate & understand nuance (Tab)",
  },
  {
    value: "write",
    label: "Write",
    description: "Rewrite into natural English (Tab)",
  },
];

export const QUICK_CHIPS: Record<Action, ReadonlyArray<{ label: string; prompt: string }>> = {
  understand: [
    { label: "Plain terms", prompt: "用更直白、口语化的中文再解释一下核心意思和潜台词。" },
    { label: "Examples", prompt: "用原文里最地道的一个表达造 2 个真实工作/日常例句并附中文。" },
    { label: "Alternatives", prompt: "母语者还有哪些常见近义或更自然的说法？简要对比。" },
  ],
  write: [
    {
      label: "Casual",
      prompt:
        "Rewrite this in a relaxed, natural Slack/chat tone. Output ONLY the English version directly on line 1 without any heading.",
    },
    {
      label: "Formal",
      prompt:
        "Rewrite this in a polished, professional email tone. Output ONLY the English version directly on line 1 without any heading.",
    },
    {
      label: "Softer",
      prompt:
        "Soften the tone so it sounds tactful and collaborative rather than blunt. Output ONLY the English version directly on line 1 without any heading.",
    },
    {
      label: "Shorter",
      prompt:
        "Make this tighter and more concise while keeping the exact meaning. Output ONLY the English version directly on line 1 without any heading.",
    },
  ],
};

export const PROFILE_DIMENSIONS: ReadonlyArray<{ value: ProfileDimensionName; label: string }> = [
  { value: "reading", label: "Reading" },
  { value: "vocabulary", label: "Vocabulary" },
  { value: "grammar", label: "Grammar" },
  { value: "pragmatics", label: "Pragmatics" },
];

export const DEMO_SESSION: Session = {
  sessionId: "preview",
  action: "understand",
  selectedText: "pleased to announce ive been awarded the title of most obscure and forgotten former fyad",
  messages: [
    {
      id: "u",
      turnId: "t",
      role: "user",
      content: "pleased to announce ive been awarded the title of most obscure and forgotten former fyad",
      timestamp: new Date().toISOString(),
    },
    {
      id: "a",
      turnId: "t",
      role: "assistant",
      content:
        "很高兴宣布，我被授予了“最默默无闻、最被遗忘的前 FYAD 成员”这一称号。\n\n> 语气：带有明显的自嘲和网络幽默，把负面评价包装成正式奖项。",
      timestamp: new Date().toISOString(),
    },
  ],
};

export const DEMO_PROFILE: LearnerProfile = {
  framework: "CEFR",
  updatedAt: new Date().toISOString(),
  conversationsObserved: 4,
  overall: {
    level: "B1",
    confidence: 0.64,
    rationale: "能够理解真实技术文本的主旨；遇到习惯表达和隐含语气时，适合补充针对性说明。",
  },
  dimensions: [
    {
      dimension: "reading",
      level: "B1",
      confidence: 0.72,
      evidence: "能够跟随主要论点，并识别作者给出的实际建议。",
      updatedAt: new Date().toISOString(),
    },
    {
      dimension: "vocabulary",
      level: "B1",
      confidence: 0.58,
      evidence: "能够理解常见技术词汇，并针对陌生表达提出具体问题。",
      updatedAt: new Date().toISOString(),
    },
    {
      dimension: "grammar",
      level: "B1",
      confidence: 0.61,
      evidence: "能够识别常见从句结构；理解压缩句式时偶尔需要提示。",
      updatedAt: new Date().toISOString(),
    },
    {
      dimension: "pragmatics",
      level: "A2",
      confidence: 0.46,
      evidence: "理解隐含语气、反讽和对话意图时仍会受益于解释。",
      updatedAt: new Date().toISOString(),
    },
  ],
  recentObservations: [
    {
      dimension: "pragmatics",
      cefrLevel: "A2",
      descriptor: "正在建立对短帖中隐含语气的识别能力。",
      evidence: "曾追问一段产品公告是在陈述事实还是表达调侃。",
      evidenceCount: 2,
      firstSeenAt: new Date().toISOString(),
      lastSeenAt: new Date().toISOString(),
    },
  ],
};
