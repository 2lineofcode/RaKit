use super::Agent;

/// Hook event, matcher and the event kind it reports.
pub(super) type Hook = (&'static str, Option<&'static str>, &'static str);

const CLAUDE: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    (
        "PreToolUse",
        Some("AskUserQuestion|ExitPlanMode"),
        "blocked",
    ),
    ("PermissionRequest", None, "blocked"),
    (
        "Notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("PostToolUse", None, "resume"),
    ("PostToolUseFailure", None, "resume"),
    ("PermissionDenied", None, "resume"),
    ("Stop", None, "done"),
    ("StopFailure", None, "failed"),
    ("SessionEnd", None, "end"),
];

const CODEX: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    ("PermissionRequest", None, "blocked"),
    ("PostToolUse", None, "resume"),
    ("Stop", None, "done"),
    ("Interrupt", None, "cancelled"),
    ("SessionEnd", None, "end"),
];

const GEMINI: &[Hook] = &[
    ("SessionStart", None, "start"),
    ("BeforeAgent", None, "prompt"),
    ("Notification", Some("ToolPermission"), "blocked"),
    ("AfterTool", None, "resume"),
    ("AfterAgent", None, "done"),
    ("SessionEnd", None, "end"),
];

/// Antigravity has no permission event. `PreInvocation` runs before every model call.
const ANTIGRAVITY: &[Hook] = &[
    ("PreInvocation", None, "prompt"),
    ("PostToolUse", Some("*"), "resume"),
    ("Stop", None, "done"),
];

/// No `sessionStart`: nothing documents that it runs before the first prompt's hook.
const COPILOT: &[Hook] = &[
    ("userPromptSubmitted", None, "prompt"),
    (
        "notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("postToolUse", None, "resume"),
    ("postToolUseFailure", None, "resume"),
    ("agentStop", None, "done"),
    ("sessionEnd", None, "end"),
];

const DROID: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    (
        "Notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("PostToolUse", None, "resume"),
    ("Stop", None, "done"),
    ("SessionEnd", None, "end"),
];

impl Agent {
    pub(super) fn hooks(self) -> &'static [Hook] {
        match self {
            Self::Claude => CLAUDE,
            Self::Codex => CODEX,
            Self::Gemini => GEMINI,
            Self::Antigravity => ANTIGRAVITY,
            Self::Copilot => COPILOT,
            Self::Droid => DROID,
            Self::Amp => &[],
        }
    }
}
