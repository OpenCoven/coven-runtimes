//! Manifest validation.
//!
//! Enforces every rule `coven`'s `ExternalHarnessAdapterSpec::into_spec`
//! enforces today (id charset, executable shape, required label / install_hint,
//! duplicate ids, built-in collisions) **plus** the cross-field invariants the
//! new capability model introduces:
//!
//! - `capabilities.stream` requires `stream_args`.
//! - `capabilities.preassigned_session_id` requires the session id flag on the
//!   active launch path: `stream_args.session_id_flag` for streaming adapters,
//!   `continuity_args.session_id_flag` otherwise.
//! - `continuity_args` must declare a usable init or resume launch, and its
//!   `session_id_flag` is dead config without `preassigned_session_id`.
//! - a `sandbox` mapping must have a non-empty flag and both values (flag
//!   form), or a non-empty argv list per policy (args form).
//! - `model_arg_template` must contain the `{model}` placeholder.
//! - `model_id_transform: preserve` requires a declared model mechanism.
//! - a non-default `stream_protocol` requires `capabilities.stream`.
//! - `effort_flag` must be non-blank and requires `capabilities.think` or
//!   `capabilities.speed`.
//! - `models_command` and `add_dir_flag` must be non-blank when present.
//!
//! Validation is pure (no filesystem, no process spawning) so it runs anywhere:
//! `conjure validate`, coven's loader, and CI all share the same rules.

use crate::capabilities::Capabilities;
use crate::manifest::{AdapterManifest, ModelIdTransform, RuntimeAdapter, StreamProtocol};
use crate::sandbox::SandboxMapping;

/// Ids reserved by coven's built-in harnesses. A manifest adapter may not
/// reuse these (mirrors coven's built-in-collision check).
pub const BUILT_IN_IDS: &[&str] = &["codex", "claude"];

/// A single validation problem, tagged with the adapter id it belongs to
/// (or `None` for manifest-level issues like duplicate ids).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub adapter_id: Option<String>,
    pub field: &'static str,
    pub message: String,
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.adapter_id {
            Some(id) => write!(f, "adapter `{id}` [{}]: {}", self.field, self.message),
            None => write!(f, "manifest [{}]: {}", self.field, self.message),
        }
    }
}

/// Validate an entire manifest. Returns all problems found (not just the first)
/// so `conjure validate` can report everything in one pass.
pub fn validate_manifest(manifest: &AdapterManifest) -> Vec<ValidationError> {
    let mut errors = Vec::new();

    if manifest.adapters.is_empty() {
        errors.push(ValidationError {
            adapter_id: None,
            field: "adapters",
            message: "manifest declares no adapters".into(),
        });
    }

    // Duplicate-id detection across the manifest.
    let mut seen: Vec<String> = Vec::new();
    for adapter in &manifest.adapters {
        let id = adapter.id.trim().to_lowercase();
        if seen.contains(&id) {
            errors.push(ValidationError {
                adapter_id: Some(id.clone()),
                field: "id",
                message: "duplicate adapter id within manifest".into(),
            });
        } else {
            seen.push(id);
        }
    }

    for adapter in &manifest.adapters {
        validate_adapter_into(adapter, &mut errors);
    }
    errors
}

/// Validate one adapter in isolation. Convenience wrapper over the internal
/// accumulator form.
pub fn validate_adapter(adapter: &RuntimeAdapter) -> Vec<ValidationError> {
    let mut errors = Vec::new();
    validate_adapter_into(adapter, &mut errors);
    errors
}

fn validate_adapter_into(adapter: &RuntimeAdapter, errors: &mut Vec<ValidationError>) {
    let id = adapter.id.trim().to_lowercase();
    let tag = || Some(id.clone());

    // ── id ────────────────────────────────────────────────────────────────
    if id.is_empty() {
        errors.push(err(tag(), "id", "adapter id must not be empty"));
    } else if !valid_adapter_id(&id) {
        errors.push(err(
            tag(),
            "id",
            "invalid id; use lowercase letters, digits, '.', '_' or '-'",
        ));
    }
    if BUILT_IN_IDS.contains(&id.as_str()) {
        errors.push(err(
            tag(),
            "id",
            "id collides with a built-in harness (codex, claude)",
        ));
    }

    // ── executable ──────────────────────────────────────────────────────────
    let exe = adapter.executable.trim();
    if exe.is_empty() {
        errors.push(err(tag(), "executable", "executable must not be empty"));
    } else if exe.contains('/') || exe.contains('\\') || exe.chars().any(char::is_whitespace) {
        errors.push(err(
            tag(),
            "executable",
            "executable must be a bare command name (no path separators or whitespace)",
        ));
    }

    // ── required text ─────────────────────────────────────────────────────
    if adapter.label.trim().is_empty() {
        errors.push(err(tag(), "label", "label must not be empty"));
    }
    if adapter.install_hint.trim().is_empty() {
        errors.push(err(tag(), "install_hint", "install_hint must not be empty"));
    }

    if let Some(version) = adapter.version.as_deref() {
        if !valid_registry_version(version) {
            errors.push(err(
                tag(),
                "version",
                &format!("version `{version}` is not valid semver"),
            ));
        }
    }

    // ── prompt binding ──────────────────────────────────────────────────────
    // A present-but-blank flag would make consumers emit a malformed
    // `=<prompt>` argument instead of falling back to a positional prompt.
    if let Some(flag) = adapter.prompt_flag.as_deref() {
        if flag.trim().is_empty() {
            errors.push(err(
                tag(),
                "prompt_flag",
                "`prompt_flag` must not be blank; omit it for a positional prompt",
            ));
        }
    }
    if let Some(flag) = adapter.interactive_prompt_flag.as_deref() {
        if flag.trim().is_empty() {
            errors.push(err(
                tag(),
                "interactive_prompt_flag",
                "`interactive_prompt_flag` must not be blank; omit it for a positional prompt",
            ));
        }
    }

    // ── model selection ─────────────────────────────────────────────────────
    if adapter
        .model_flag
        .as_deref()
        .is_some_and(|flag| flag.trim().is_empty())
    {
        errors.push(err(
            tag(),
            "model_flag",
            "`model_flag` must not be blank; omit it when the runtime has no model flag",
        ));
    }
    if let Some(template) = adapter.model_arg_template.as_deref() {
        if !template.contains("{model}") {
            errors.push(err(
                tag(),
                "model_arg_template",
                "template must contain the `{model}` placeholder",
            ));
        }
    }
    if adapter.model_id_transform == ModelIdTransform::Preserve && !adapter.supports_model() {
        errors.push(err(
            tag(),
            "model_id_transform",
            "`preserve` requires model_flag or model_arg_template",
        ));
    }

    if let Some(args) = &adapter.models_command {
        if args.is_empty() || args.iter().any(|arg| arg.trim().is_empty()) {
            errors.push(err(
                tag(),
                "models_command",
                "`models_command` must list at least one argument and no blank ones",
            ));
        }
    }

    // ── additional directories ──────────────────────────────────────────────
    if adapter
        .add_dir_flag
        .as_deref()
        .is_some_and(|flag| flag.trim().is_empty())
    {
        errors.push(err(
            tag(),
            "add_dir_flag",
            "`add_dir_flag` must not be blank; omit it when the runtime has none",
        ));
    }

    // ── sandbox mapping ─────────────────────────────────────────────────────
    match &adapter.sandbox {
        Some(SandboxMapping::Flag {
            flag,
            full,
            read_only,
        }) => {
            if flag.trim().is_empty() {
                errors.push(err(tag(), "sandbox.flag", "sandbox flag must not be empty"));
            }
            if full.trim().is_empty() {
                errors.push(err(
                    tag(),
                    "sandbox.full",
                    "sandbox `full` value must not be empty",
                ));
            }
            if read_only.trim().is_empty() {
                errors.push(err(
                    tag(),
                    "sandbox.read_only",
                    "sandbox `read_only` value must not be empty",
                ));
            }
        }
        Some(SandboxMapping::Args {
            full_args,
            read_only_args,
        }) => {
            if full_args.iter().all(|t| t.trim().is_empty()) {
                errors.push(err(
                    tag(),
                    "sandbox.full_args",
                    "sandbox `full_args` must contain at least one non-empty token",
                ));
            }
            if read_only_args.iter().all(|t| t.trim().is_empty()) {
                errors.push(err(
                    tag(),
                    "sandbox.read_only_args",
                    "sandbox `read_only_args` must contain at least one non-empty token",
                ));
            }
        }
        None => {}
    }

    // ── capability cross-checks ───────────────────────────────────────────
    validate_capabilities(adapter, &id, errors);
}

fn validate_capabilities(adapter: &RuntimeAdapter, id: &str, errors: &mut Vec<ValidationError>) {
    let Capabilities {
        stream,
        preassigned_session_id,
        think,
        speed,
    } = adapter.capabilities;
    let tag = || Some(id.to_string());

    if adapter.stream_protocol == StreamProtocol::Unknown {
        errors.push(err(
            tag(),
            "stream_protocol",
            "`stream_protocol` is not a protocol this spec version knows (claude-stream-json, agy-stream-json)",
        ));
    }
    if !adapter.stream_protocol.is_default() && !stream {
        errors.push(err(
            tag(),
            "stream_protocol",
            "`stream_protocol` provided but `capabilities.stream` is false (dead config)",
        ));
    }
    match adapter.effort_flag.as_deref().map(str::trim) {
        Some("") => errors.push(err(
            tag(),
            "effort_flag",
            "`effort_flag` must not be blank; omit it when the runtime has none",
        )),
        Some(_) if !think && !speed => errors.push(err(
            tag(),
            "effort_flag",
            "`effort_flag` provided but neither `capabilities.think` nor \
             `capabilities.speed` is set (dead config)",
        )),
        _ => {}
    }

    match (&adapter.stream_args, stream) {
        (None, true) => errors.push(err(
            tag(),
            "capabilities.stream",
            "declares stream but no `stream_args` provided",
        )),
        (Some(_), false) => errors.push(err(
            tag(),
            "stream_args",
            "`stream_args` provided but `capabilities.stream` is false (dead config)",
        )),
        (Some(args), true) => {
            if args.prefix_args.is_empty() {
                errors.push(err(
                    tag(),
                    "stream_args.prefix_args",
                    "stream mode requires non-empty `prefix_args`",
                ));
            }
        }
        (None, false) => {}
    }

    if let Some(continuity) = &adapter.continuity_args {
        if continuity
            .resume_flag
            .as_deref()
            .is_some_and(|flag| flag.trim().is_empty())
        {
            errors.push(err(
                tag(),
                "continuity_args.resume_flag",
                "`continuity_args.resume_flag` must not be blank; omit it for a positional resume id",
            ));
        }
        if !continuity.has_init_launch() && !continuity.has_resume_launch() {
            errors.push(err(
                tag(),
                "continuity_args",
                "provides `continuity_args` but no usable init or resume launch args",
            ));
        }
        if continuity.session_id_flag().is_some() && !preassigned_session_id {
            errors.push(err(
                tag(),
                "continuity_args.session_id_flag",
                "provides `continuity_args.session_id_flag` but \
                 `capabilities.preassigned_session_id` is false (dead config)",
            ));
        }
    }

    if preassigned_session_id {
        let stream_flag = adapter
            .stream_args
            .as_ref()
            .and_then(|a| a.session_id_flag.as_deref())
            .is_some_and(|f| !f.trim().is_empty());
        let continuity_flag = adapter
            .continuity_args
            .as_ref()
            .and_then(|a| a.session_id_flag())
            .is_some();
        // The flag must live on the launch path that actually runs: a
        // streaming adapter receives the pre-assigned id through
        // `stream_args`, so a continuity-only flag would validate here but
        // never reach the streaming process.
        if stream && !stream_flag {
            errors.push(err(
                tag(),
                "capabilities.preassigned_session_id",
                "declares preassigned session id with stream mode but no \
                 `stream_args.session_id_flag` (a streaming launch cannot \
                 receive the id through `continuity_args`)",
            ));
        } else if !stream && !continuity_flag {
            errors.push(err(
                tag(),
                "capabilities.preassigned_session_id",
                "declares preassigned session id but no \
                 `continuity_args.session_id_flag`",
            ));
        }
    }
}

const MANIFEST_ROOT_FIELDS: &[&str] = &["adapters"];
const ADAPTER_FIELDS: &[&str] = &[
    "id",
    "label",
    "executable",
    "interactive_prompt_prefix_args",
    "interactivePromptPrefixArgs",
    "non_interactive_prompt_prefix_args",
    "nonInteractivePromptPrefixArgs",
    "prompt_flag",
    "promptFlag",
    "interactive_prompt_flag",
    "interactivePromptFlag",
    "install_hint",
    "system_prompt_flag",
    "systemPromptFlag",
    "model_flag",
    "modelFlag",
    "model_arg_template",
    "modelArgTemplate",
    "model_id_transform",
    "modelIdTransform",
    "capabilities",
    "sandbox",
    "stream_args",
    "streamArgs",
    "continuity_args",
    "continuityArgs",
    "add_dir_flag",
    "addDirFlag",
    "stream_protocol",
    "streamProtocol",
    "effort_flag",
    "effortFlag",
    "models_command",
    "modelsCommand",
    "version",
    "homepage",
    "description",
];
const CAPABILITIES_FIELDS: &[&str] = &[
    "stream",
    "preassigned_session_id",
    "preassignedSessionId",
    "think",
    "speed",
];
const SANDBOX_FIELDS: &[&str] = &[
    "flag",
    "full",
    "read_only",
    "readOnly",
    "read-only",
    "full_args",
    "fullArgs",
    "read_only_args",
    "readOnlyArgs",
];
const STREAM_ARGS_FIELDS: &[&str] = &[
    "prefix_args",
    "prefixArgs",
    "session_id_flag",
    "sessionIdFlag",
    "resume_flag",
    "resumeFlag",
];
const CONTINUITY_ARGS_FIELDS: &[&str] = &[
    "init_prefix_args",
    "initPrefixArgs",
    "resume_prefix_args",
    "resumePrefixArgs",
    "session_id_flag",
    "sessionIdFlag",
    "resume_flag",
    "resumeFlag",
];

fn sweep(value: &serde_json::Value, allowed: &[&str], path: &str, out: &mut Vec<String>) {
    let Some(object) = value.as_object() else {
        return;
    };
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            out.push(format!("{path}.{key}"));
        }
    }
}

/// Report content inside one raw adapter object that this spec version does
/// not recognize: unknown keys at every nesting level (with per-block
/// allowlists, so a key in the wrong block is flagged too).
/// Paths are prefixed with `base` (e.g. `adapters[0]`).
///
/// Shared by [`unknown_manifest_fields`] and the registry's raw index check so
/// `conjure` — the authoring and mutation surface — can refuse content it
/// would otherwise silently drop or rewrite.
pub fn unknown_adapter_fields(adapter: &serde_json::Value, base: &str) -> Vec<String> {
    let mut out = Vec::new();
    sweep(adapter, ADAPTER_FIELDS, base, &mut out);
    if let Some(capabilities) = adapter.get("capabilities") {
        sweep(
            capabilities,
            CAPABILITIES_FIELDS,
            &format!("{base}.capabilities"),
            &mut out,
        );
    }
    if let Some(sandbox) = adapter.get("sandbox") {
        sweep(
            sandbox,
            SANDBOX_FIELDS,
            &format!("{base}.sandbox"),
            &mut out,
        );
    }
    // Each launch-args block gets its own allowlist so a key nested in the
    // wrong block (e.g. `init_prefix_args` under `stream_args`) is reported,
    // not just globally-unknown names.
    for (field, alias, allowed) in [
        ("stream_args", "streamArgs", STREAM_ARGS_FIELDS),
        ("continuity_args", "continuityArgs", CONTINUITY_ARGS_FIELDS),
    ] {
        for key in [field, alias] {
            if let Some(args) = adapter.get(key) {
                sweep(args, allowed, &format!("{base}.{key}"), &mut out);
            }
        }
    }
    out
}

/// Authoring-time strictness: report fields in a raw manifest JSON document
/// that no version of this spec recognizes (typos, misplaced keys). Parsing
/// itself is tolerant of unknown fields for forward compatibility, so this
/// check is the authoring layer's typo guard — `conjure validate` (and
/// `conjure`'s shared manifest loader) run it and fail on any hit.
///
/// The allowlists are kept in lockstep with the structs by the
/// `unknown_field_allowlists_match_serialization` test.
pub fn unknown_manifest_fields(raw: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    sweep(raw, MANIFEST_ROOT_FIELDS, "manifest", &mut out);
    let adapters = raw
        .get("adapters")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for (index, adapter) in adapters.iter().enumerate() {
        out.extend(unknown_adapter_fields(
            adapter,
            &format!("adapters[{index}]"),
        ));
    }
    out
}

fn err(adapter_id: Option<String>, field: &'static str, message: &str) -> ValidationError {
    ValidationError {
        adapter_id,
        field,
        message: message.to_string(),
    }
}

/// Adapter id charset check, matching coven's `valid_adapter_id`:
/// non-empty, ASCII, and every char is a lowercase letter, digit, `.`, `_`, or `-`.
pub fn valid_adapter_id(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_' || c == '-'
        })
}

/// Minimal semver accepted by the registry: exactly `major.minor.patch`, with
/// numeric components. Pre-release and build metadata are not ordered yet.
pub fn valid_registry_version(value: &str) -> bool {
    parse_registry_version(value).is_some()
}

/// Parse a registry version as strict `major.minor.patch` semver.
///
/// This is the single semver reader shared by the spec's validation, the
/// registry's "latest" resolution, and `conjure registry`'s sorting, so all
/// three always accept exactly the same strings. Numeric components follow
/// SemVer 2.0.0's numeric-identifier rule: ASCII digits only (no sign, no
/// whitespace) and no leading zeros — so `1.02.0` can't shadow `1.2.0`.
pub fn parse_registry_version(value: &str) -> Option<(u64, u64, u64)> {
    fn numeric(part: &str) -> Option<u64> {
        let strict = part.bytes().all(|b| b.is_ascii_digit())
            && !part.is_empty()
            && (part.len() == 1 || !part.starts_with('0'));
        if strict {
            part.parse().ok()
        } else {
            None
        }
    }
    let mut parts = value.split('.');
    let major = numeric(parts.next()?)?;
    let minor = numeric(parts.next()?)?;
    let patch = numeric(parts.next()?)?;
    if parts.next().is_some() {
        return None; // more than 3 segments
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ContinuityArgs, StreamArgs};
    use crate::sandbox::SandboxMapping;

    fn base_adapter(id: &str) -> RuntimeAdapter {
        RuntimeAdapter {
            id: id.into(),
            label: "Test".into(),
            executable: "test".into(),
            interactive_prompt_prefix_args: vec![],
            non_interactive_prompt_prefix_args: vec!["exec".into()],
            prompt_flag: None,
            interactive_prompt_flag: None,
            install_hint: "install it".into(),
            system_prompt_flag: None,
            model_flag: None,
            model_arg_template: None,
            model_id_transform: ModelIdTransform::StripProvider,
            capabilities: Capabilities::BASELINE,
            sandbox: None,
            stream_args: None,
            add_dir_flag: None,
            stream_protocol: Default::default(),
            effort_flag: None,
            models_command: None,
            continuity_args: None,
            version: None,
            homepage: None,
            description: None,
        }
    }

    #[test]
    fn baseline_adapter_is_valid() {
        assert!(validate_adapter(&base_adapter("hermes")).is_empty());
    }

    #[test]
    fn rejects_built_in_id_collision() {
        let errs = validate_adapter(&base_adapter("codex"));
        assert!(errs.iter().any(|e| e.field == "id"));
    }

    #[test]
    fn rejects_bad_id_charset() {
        let errs = validate_adapter(&base_adapter("Bad Id!"));
        assert!(errs.iter().any(|e| e.field == "id"));
    }

    #[test]
    fn rejects_executable_with_path_or_space() {
        let mut a = base_adapter("x");
        a.executable = "bin/x".into();
        assert!(validate_adapter(&a).iter().any(|e| e.field == "executable"));

        let mut b = base_adapter("y");
        b.executable = "two words".into();
        assert!(validate_adapter(&b).iter().any(|e| e.field == "executable"));
    }

    #[test]
    fn rejects_empty_label_and_hint() {
        let mut a = base_adapter("x");
        a.label = "  ".into();
        a.install_hint = "".into();
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| e.field == "label"));
        assert!(errs.iter().any(|e| e.field == "install_hint"));
    }

    #[test]
    fn rejects_non_semver_version() {
        let mut a = base_adapter("x");
        a.version = Some("not-semver".into());
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "version" && e.message.contains("not valid semver")));
    }

    #[test]
    fn parse_registry_version_accepts_strict_semver_only() {
        assert_eq!(parse_registry_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_registry_version("0.0.0"), Some((0, 0, 0)));
        assert_eq!(parse_registry_version("10.20.30"), Some((10, 20, 30)));

        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.3-beta", // pre-release not ordered yet
            "01.2.3",     // leading zero
            "1.02.3",     // leading zero would shadow 1.2.3
            "+1.2.3",     // u64::from_str would accept the sign
            " 1.2.3",     // whitespace
            "1.2.3 ",     // whitespace
            "1..3",
            "1.2.x",
        ] {
            assert_eq!(parse_registry_version(bad), None, "accepted `{bad}`");
            assert!(!valid_registry_version(bad), "accepted `{bad}`");
        }
    }

    #[test]
    fn stream_requires_stream_args() {
        let mut a = base_adapter("x");
        a.capabilities.stream = true;
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| e.field == "capabilities.stream"));
    }

    #[test]
    fn stream_args_without_capability_is_dead_config() {
        let mut a = base_adapter("x");
        a.stream_args = Some(StreamArgs {
            prefix_args: vec!["-p".into()],
            session_id_flag: None,
            resume_flag: None,
        });
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| e.field == "stream_args"));
    }

    #[test]
    fn preassigned_session_requires_flag() {
        let mut a = base_adapter("x");
        a.capabilities.stream = true;
        a.capabilities.preassigned_session_id = true;
        a.stream_args = Some(StreamArgs {
            prefix_args: vec!["-p".into()],
            session_id_flag: None,
            resume_flag: None,
        });
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "capabilities.preassigned_session_id"));
    }

    /// A streaming adapter must carry the session flag in `stream_args`; a
    /// continuity-only flag cannot reach a streaming launch (Codex review).
    #[test]
    fn preassigned_streaming_session_rejects_continuity_only_flag() {
        let mut a = base_adapter("x");
        a.capabilities.stream = true;
        a.capabilities.preassigned_session_id = true;
        a.stream_args = Some(StreamArgs {
            prefix_args: vec!["-p".into()],
            session_id_flag: None,
            resume_flag: None,
        });
        a.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["--print".into()],
            resume_prefix_args: vec!["--print".into()],
            session_id_flag: Some("--session-id".into()),
            resume_flag: Some("--resume".into()),
        });
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "capabilities.preassigned_session_id"
                && e.message.contains("stream_args.session_id_flag")));
    }

    /// A continuity-only session-id flag (no stream mode at all) satisfies the
    /// preassigned-session requirement — the Grok Build shape.
    #[test]
    fn preassigned_session_accepts_continuity_flag() {
        let mut a = base_adapter("grok");
        a.capabilities.preassigned_session_id = true;
        a.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["--output-format".into(), "plain".into()],
            resume_prefix_args: vec!["--output-format".into(), "plain".into()],
            session_id_flag: Some("--session-id".into()),
            resume_flag: Some("--resume".into()),
        });
        assert!(
            validate_adapter(&a).is_empty(),
            "{:?}",
            validate_adapter(&a)
        );
    }

    #[test]
    fn continuity_args_require_a_usable_launch() {
        let mut a = base_adapter("x");
        a.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["  ".into()],
            resume_prefix_args: vec![],
            session_id_flag: None,
            resume_flag: None,
        });
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "continuity_args" && e.message.contains("no usable init")));
    }

    #[test]
    fn continuity_session_flag_without_capability_is_dead_config() {
        let mut a = base_adapter("x");
        a.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec![],
            resume_prefix_args: vec![],
            session_id_flag: Some("--session-id".into()),
            resume_flag: None,
        });
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "continuity_args.session_id_flag"
                && e.message.contains("dead config")));
    }

    #[test]
    fn valid_streaming_adapter_passes() {
        let mut a = base_adapter("aria");
        a.capabilities.stream = true;
        a.capabilities.preassigned_session_id = true;
        a.stream_args = Some(StreamArgs {
            prefix_args: vec!["-p".into(), "stream-json".into()],
            session_id_flag: Some("--session-id".into()),
            resume_flag: Some("--resume".into()),
        });
        assert!(
            validate_adapter(&a).is_empty(),
            "{:?}",
            validate_adapter(&a)
        );
    }

    #[test]
    fn model_template_requires_placeholder() {
        let mut a = base_adapter("x");
        a.model_arg_template = Some("-c model=fixed".into());
        assert!(validate_adapter(&a)
            .iter()
            .any(|e| e.field == "model_arg_template"));

        a.model_arg_template = Some("-c model={model}".into());
        assert!(!validate_adapter(&a)
            .iter()
            .any(|e| e.field == "model_arg_template"));
    }

    #[test]
    fn preserve_transform_requires_model_selection() {
        let mut adapter = base_adapter("x");
        adapter.model_id_transform = ModelIdTransform::Preserve;
        let errors = validate_adapter(&adapter);
        assert!(errors.iter().any(|error| {
            error.field == "model_id_transform"
                && error
                    .message
                    .contains("requires model_flag or model_arg_template")
        }));

        adapter.model_flag = Some("--model".into());
        assert!(validate_adapter(&adapter).is_empty());

        adapter.model_flag = None;
        adapter.model_arg_template = Some("-c model={model}".into());
        assert!(validate_adapter(&adapter).is_empty());
    }

    #[test]
    fn preserve_transform_null_selectors_do_not_satisfy_model_selection() {
        let manifest = AdapterManifest::from_json(
            r#"{
                "adapters": [{
                    "id": "x",
                    "label": "X",
                    "executable": "x",
                    "install_hint": "install",
                    "model_flag": null,
                    "model_arg_template": null,
                    "model_id_transform": "preserve"
                }]
            }"#,
        )
        .unwrap();
        let errors = validate_adapter(&manifest.adapters[0]);
        assert!(errors
            .iter()
            .any(|error| error.field == "model_id_transform"));
    }

    #[test]
    fn blank_model_flag_is_rejected_and_does_not_support_preserve() {
        let mut adapter = base_adapter("x");
        adapter.model_flag = Some(" \t ".into());
        adapter.model_id_transform = ModelIdTransform::Preserve;

        let errors = validate_adapter(&adapter);
        assert!(errors.iter().any(|error| {
            error.field == "model_flag" && error.message.contains("must not be blank")
        }));
        assert!(errors
            .iter()
            .any(|error| error.field == "model_id_transform"));
    }

    #[test]
    fn sandbox_flag_form_requires_non_empty_values() {
        let mut a = base_adapter("x");
        a.sandbox = Some(SandboxMapping::Flag {
            flag: "".into(),
            full: "".into(),
            read_only: "".into(),
        });
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| e.field == "sandbox.flag"));
        assert!(errs.iter().any(|e| e.field == "sandbox.full"));
        assert!(errs.iter().any(|e| e.field == "sandbox.read_only"));
    }

    #[test]
    fn sandbox_args_form_requires_non_empty_lists() {
        let mut a = base_adapter("x");
        a.sandbox = Some(SandboxMapping::Args {
            full_args: vec![],
            read_only_args: vec!["  ".into()],
        });
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| e.field == "sandbox.full_args"));
        assert!(errs.iter().any(|e| e.field == "sandbox.read_only_args"));
    }

    #[test]
    fn sandbox_args_form_valid_passes() {
        let mut a = base_adapter("copilot-test");
        a.sandbox = Some(SandboxMapping::Args {
            full_args: vec!["--allow-all".into()],
            read_only_args: vec!["--deny-tool".into(), "write".into()],
        });
        assert!(
            validate_adapter(&a).is_empty(),
            "{:?}",
            validate_adapter(&a)
        );
    }

    #[test]
    fn blank_prompt_flags_are_rejected() {
        let mut a = base_adapter("x");
        a.prompt_flag = Some("".into());
        a.interactive_prompt_flag = Some("  ".into());
        let errs = validate_adapter(&a);
        assert!(errs
            .iter()
            .any(|e| e.field == "prompt_flag" && e.message.contains("must not be blank")));
        assert!(errs.iter().any(
            |e| e.field == "interactive_prompt_flag" && e.message.contains("must not be blank")
        ));

        let mut ok = base_adapter("y");
        ok.prompt_flag = Some("--single".into());
        ok.interactive_prompt_flag = Some("--single".into());
        assert!(
            validate_adapter(&ok).is_empty(),
            "{:?}",
            validate_adapter(&ok)
        );
    }

    #[test]
    fn blank_continuity_resume_flag_is_rejected() {
        let mut a = base_adapter("x");
        a.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["run".into()],
            resume_prefix_args: vec!["run".into()],
            session_id_flag: None,
            resume_flag: Some("  ".into()),
        });
        let errs = validate_adapter(&a);
        assert!(errs.iter().any(|e| {
            e.field == "continuity_args.resume_flag" && e.message.contains("must not be blank")
        }));

        let mut ok = base_adapter("y");
        ok.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["run".into()],
            resume_prefix_args: vec!["run".into()],
            session_id_flag: None,
            resume_flag: Some("--resume".into()),
        });
        assert!(
            validate_adapter(&ok).is_empty(),
            "{:?}",
            validate_adapter(&ok)
        );
    }

    /// Drift guard for the authoring allowlists: everything the structs
    /// serialize (grok-shaped and claude-shaped, exercising every block) must
    /// pass `unknown_manifest_fields`, camelCase alias spellings must pass,
    /// and a typo at each nesting level must be reported.
    #[test]
    fn unknown_field_allowlists_match_serialization() {
        let mut grok = base_adapter("grok");
        grok.prompt_flag = Some("--single".into());
        grok.interactive_prompt_flag = Some("--single".into());
        grok.system_prompt_flag = Some("--rules".into());
        grok.model_flag = Some("--model".into());
        grok.model_arg_template = Some("-c model={model}".into());
        grok.model_id_transform = ModelIdTransform::Preserve;
        grok.capabilities.preassigned_session_id = true;
        grok.sandbox = Some(SandboxMapping::Args {
            full_args: vec!["--sandbox".into(), "off".into()],
            read_only_args: vec!["--sandbox".into(), "read-only".into()],
        });
        grok.continuity_args = Some(ContinuityArgs {
            init_prefix_args: vec!["run".into()],
            resume_prefix_args: vec!["run".into()],
            session_id_flag: Some("--session-id".into()),
            resume_flag: Some("--resume".into()),
        });
        grok.version = Some("1.0.0".into());
        grok.homepage = Some("https://example.com".into());
        grok.description = Some("desc".into());

        let mut claude = base_adapter("claude-like");
        claude.capabilities.stream = true;
        claude.capabilities.preassigned_session_id = true;
        claude.sandbox = Some(SandboxMapping::Flag {
            flag: "--permission-mode".into(),
            full: "bypassPermissions".into(),
            read_only: "plan".into(),
        });
        claude.stream_args = Some(StreamArgs {
            prefix_args: vec!["-p".into()],
            session_id_flag: Some("--session-id".into()),
            resume_flag: Some("--resume".into()),
        });

        let manifest = AdapterManifest {
            adapters: vec![grok, claude],
        };
        let serialized = serde_json::to_value(&manifest).unwrap();
        assert_eq!(
            unknown_manifest_fields(&serialized),
            Vec::<String>::new(),
            "serialized structs must satisfy the authoring allowlists"
        );

        let camel: serde_json::Value = serde_json::from_str(
            r#"{"adapters":[{
                "id":"x","label":"X","executable":"x","install_hint":"hint",
                "promptFlag":"--single","interactivePromptFlag":"--single",
                "interactivePromptPrefixArgs":[],"nonInteractivePromptPrefixArgs":["run"],
                "systemPromptFlag":null,"modelFlag":"--model","modelArgTemplate":null,
                "modelIdTransform":"preserve",
                "capabilities":{"preassignedSessionId":true},
                "sandbox":{"fullArgs":["a"],"readOnlyArgs":["b"]},
                "streamArgs":{"prefixArgs":["-p"],"sessionIdFlag":"--session-id","resumeFlag":"--resume"},
                "continuityArgs":{"initPrefixArgs":["run"],"resumePrefixArgs":["run"],"sessionIdFlag":"--s","resumeFlag":"--r"}
            }]}"#,
        )
        .unwrap();
        assert_eq!(unknown_manifest_fields(&camel), Vec::<String>::new());

        let typos: serde_json::Value = serde_json::from_str(
            r#"{"adapters":[{
                "id":"x","label":"X","executable":"x","install_hint":"hint",
                "capabilties":{"stream":true},
                "capabilities":{"straem":true},
                "sandbox":{"flags":"--x"},
                "stream_args":{"prefix_arg":["-p"],"init_prefix_args":["mis-nested"]},
                "continuity_args":{"init_prefix":["run"],"prefix_args":["mis-nested"]}
            }]}"#,
        )
        .unwrap();
        let found = unknown_manifest_fields(&typos);
        for expected in [
            "adapters[0].capabilties",
            "adapters[0].capabilities.straem",
            "adapters[0].sandbox.flags",
            "adapters[0].stream_args.prefix_arg",
            "adapters[0].stream_args.init_prefix_args",
            "adapters[0].continuity_args.init_prefix",
            "adapters[0].continuity_args.prefix_args",
        ] {
            assert!(
                found.contains(&expected.to_string()),
                "{expected} missing from {found:?}"
            );
        }
    }

    #[test]
    fn detects_duplicate_ids_in_manifest() {
        let manifest = AdapterManifest {
            adapters: vec![base_adapter("dup"), base_adapter("dup")],
        };
        let errs = validate_manifest(&manifest);
        assert!(errs
            .iter()
            .any(|e| e.field == "id" && e.message.contains("duplicate")));
    }

    #[test]
    fn empty_manifest_is_flagged() {
        let errs = validate_manifest(&AdapterManifest { adapters: vec![] });
        assert!(errs.iter().any(|e| e.field == "adapters"));
    }

    fn streaming_adapter(id: &str) -> RuntimeAdapter {
        let mut adapter = base_adapter(id);
        adapter.capabilities.stream = true;
        adapter.stream_args = Some(StreamArgs {
            prefix_args: vec!["--output-format".into(), "stream-json".into()],
            session_id_flag: None,
            resume_flag: None,
        });
        adapter
    }

    #[test]
    fn an_unknown_stream_protocol_is_an_authoring_error() {
        let mut adapter = streaming_adapter("x");
        adapter.stream_protocol = StreamProtocol::Unknown;
        assert!(validate_adapter(&adapter)
            .iter()
            .any(|error| error.field == "stream_protocol"
                && error.message.contains("not a protocol")));
    }

    #[test]
    fn a_stream_protocol_needs_stream_mode() {
        let mut adapter = streaming_adapter("agy");
        adapter.stream_protocol = StreamProtocol::AgyStreamJson;
        assert!(validate_adapter(&adapter).is_empty());

        let mut one_shot = base_adapter("agy");
        one_shot.stream_protocol = StreamProtocol::AgyStreamJson;
        assert!(validate_adapter(&one_shot)
            .iter()
            .any(|error| error.field == "stream_protocol"));
    }

    #[test]
    fn an_effort_flag_needs_think_or_speed_and_a_name() {
        let mut adapter = base_adapter("effort");
        adapter.effort_flag = Some("--effort".into());
        assert!(validate_adapter(&adapter)
            .iter()
            .any(|error| error.field == "effort_flag" && error.message.contains("dead config")));

        for (think, speed) in [(true, false), (false, true)] {
            adapter.capabilities.think = think;
            adapter.capabilities.speed = speed;
            assert!(validate_adapter(&adapter).is_empty());
        }

        adapter.effort_flag = Some("  ".into());
        assert!(validate_adapter(&adapter)
            .iter()
            .any(|error| error.field == "effort_flag" && error.message.contains("blank")));
    }

    #[test]
    fn a_models_command_and_an_add_dir_flag_must_not_be_blank() {
        let mut adapter = base_adapter("listing");
        adapter.models_command = Some(vec!["models".into()]);
        adapter.add_dir_flag = Some("--add-dir".into());
        assert!(validate_adapter(&adapter).is_empty());

        for command in [vec![], vec!["models".into(), " ".into()]] {
            adapter.models_command = Some(command);
            assert!(validate_adapter(&adapter)
                .iter()
                .any(|error| error.field == "models_command"));
        }
        adapter.models_command = None;
        adapter.add_dir_flag = Some(String::new());
        assert!(validate_adapter(&adapter)
            .iter()
            .any(|error| error.field == "add_dir_flag"));
    }

    #[test]
    fn coven_adapter_fields_are_known_in_both_spellings() {
        let adapter = serde_json::json!({
            "id": "agy", "label": "A", "executable": "agy", "install_hint": "i",
            "add_dir_flag": "--add-dir", "stream_protocol": "agy-stream-json",
            "effort_flag": "--effort", "models_command": ["models"],
            "addDirFlag": "--add-dir", "streamProtocol": "agy-stream-json",
            "effortFlag": "--effort", "modelsCommand": ["models"],
        });
        assert!(unknown_adapter_fields(&adapter, "adapters[0]").is_empty());
    }

    #[test]
    fn coven_adapter_fields_round_trip_and_default_ones_are_not_written() {
        let parsed: RuntimeAdapter = serde_json::from_value(serde_json::json!({
            "id": "agy", "label": "A", "executable": "agy", "install_hint": "i",
            "addDirFlag": "--add-dir", "streamProtocol": "agy-stream-json",
            "effortFlag": "--effort", "modelsCommand": ["models"],
        }))
        .expect("camelCase aliases parse");
        assert_eq!(parsed.add_dir_flag.as_deref(), Some("--add-dir"));
        assert_eq!(parsed.stream_protocol, StreamProtocol::AgyStreamJson);
        assert_eq!(parsed.effort_flag.as_deref(), Some("--effort"));
        assert_eq!(parsed.models_command, Some(vec!["models".to_string()]));
        let written = serde_json::to_value(&parsed).expect("serializes");
        assert_eq!(written["stream_protocol"], "agy-stream-json");

        let baseline = serde_json::to_value(base_adapter("plain")).expect("serializes");
        for field in [
            "add_dir_flag",
            "stream_protocol",
            "effort_flag",
            "models_command",
        ] {
            assert!(baseline.get(field).is_none(), "{field} must be omitted");
        }
    }
}
