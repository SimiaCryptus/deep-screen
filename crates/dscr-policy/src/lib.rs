use dscr_core::{
    DscrError, DscrResult, PolicyDecision, PolicyEffect, Principal, PrincipalKind, WrapperRequest,
};
use globset::Glob;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyDefaults {
    #[serde(default = "default_ask")]
    pub agent_execute: PolicyEffect,
    #[serde(default = "default_allow")]
    pub human_execute: PolicyEffect,
    #[serde(default = "default_allow")]
    pub agent_signal_own: PolicyEffect,
    #[serde(default = "default_ask")]
    pub agent_signal_other: PolicyEffect,
    #[serde(default = "default_allow")]
    pub human_signal_any: PolicyEffect,
    #[serde(default = "default_timeout")]
    pub approval_timeout_secs: u64,
}

fn default_ask() -> PolicyEffect {
    PolicyEffect::Ask
}
fn default_allow() -> PolicyEffect {
    PolicyEffect::Allow
}
fn default_timeout() -> u64 {
    300
}

impl Default for PolicyDefaults {
    fn default() -> Self {
        Self {
            agent_execute: PolicyEffect::Ask,
            human_execute: PolicyEffect::Allow,
            agent_signal_own: PolicyEffect::Allow,
            agent_signal_other: PolicyEffect::Ask,
            human_signal_any: PolicyEffect::Allow,
            approval_timeout_secs: 300,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyRule {
    pub id: String,
    pub effect: PolicyEffect,
    #[serde(default)]
    pub principals: Vec<String>,
    #[serde(default)]
    pub workspaces: Vec<String>,
    #[serde(default)]
    pub command_prefix: Vec<Vec<String>>,
    #[serde(default)]
    pub command_regex: Option<String>,
    #[serde(default)]
    pub interactive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_wrapper: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub require_wrapper_args: Vec<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyConfig {
    #[serde(default)]
    pub defaults: PolicyDefaults,
    #[serde(default)]
    pub trusted_workspace_policies: Vec<String>,
    #[serde(default)]
    pub secret_env_patterns: Vec<String>,
    #[serde(default)]
    pub rules: Vec<PolicyRule>,
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            defaults: PolicyDefaults::default(),
            trusted_workspace_policies: Vec::new(),
            secret_env_patterns: vec![
                "*_KEY".into(),
                "*_TOKEN".into(),
                "*_SECRET".into(),
                "*_PASSWORD".into(),
                "*_PASS".into(),
                "AWS_*".into(),
                "GITHUB_TOKEN".into(),
                "OPENAI_API_KEY".into(),
                "ANTHROPIC_API_KEY".into(),
                "GEMINI_API_KEY".into(),
            ],
            rules: vec![
                PolicyRule {
                    id: "deny-destructive-fs".into(),
                    effect: PolicyEffect::Deny,
                    principals: vec!["agent:*".into()],
                    workspaces: vec![],
                    command_prefix: vec![],
                    command_regex: Some(
                        r"^rm\s+.*-[a-zA-Z]*r[a-zA-Z]*f[a-zA-Z]*\s+(/|~|\$HOME)(\s|$)".into(),
                    ),
                    interactive: None,
                    require_wrapper: None,
                    require_wrapper_args: vec![],
                    reason: Some("Recursive root or home directory deletion is prohibited".into()),
                },
                PolicyRule {
                    id: "ask-shell-invocations".into(),
                    effect: PolicyEffect::Ask,
                    principals: vec!["agent:*".into()],
                    workspaces: vec![],
                    command_prefix: vec![
                        vec!["sh".into(), "-c".into()],
                        vec!["bash".into(), "-c".into()],
                        vec!["zsh".into(), "-c".into()],
                    ],
                    command_regex: None,
                    interactive: None,
                    require_wrapper: None,
                    require_wrapper_args: vec![],
                    reason: Some("Arbitrary shell invocation requires human review".into()),
                },
                PolicyRule {
                    id: "allow-readonly-git".into(),
                    effect: PolicyEffect::Allow,
                    principals: vec!["agent:*".into()],
                    workspaces: vec![],
                    command_prefix: vec![
                        vec!["git".into(), "status".into()],
                        vec!["git".into(), "diff".into()],
                        vec!["git".into(), "log".into()],
                        vec!["git".into(), "branch".into()],
                    ],
                    command_regex: None,
                    interactive: None,
                    require_wrapper: None,
                    require_wrapper_args: vec![],
                    reason: Some("Read-only git inspection is allowed".into()),
                },
            ],
        }
    }
}

pub struct PolicyEngine {
    config_path: Option<PathBuf>,
    config: RwLock<PolicyConfig>,
}

impl PolicyEngine {
    pub fn new(config: PolicyConfig, config_path: Option<PathBuf>) -> Self {
        Self {
            config_path,
            config: RwLock::new(config),
        }
    }

    pub fn load_or_default(config_path: Option<PathBuf>) -> DscrResult<Self> {
        let cfg = if let Some(ref p) = config_path {
            if p.is_file() {
                let raw = fs::read_to_string(p).map_err(|e| {
                    DscrError::InvalidInput(format!("read policy {}: {e}", p.display()))
                })?;
                toml::from_str::<PolicyConfig>(&raw).map_err(|e| {
                    DscrError::InvalidInput(format!("parse policy {}: {e}", p.display()))
                })?
            } else {
                PolicyConfig::default()
            }
        } else {
            PolicyConfig::default()
        };
        Ok(Self::new(cfg, config_path))
    }

    pub fn config_snapshot(&self) -> PolicyConfig {
        self.config.read().unwrap().clone()
    }

    pub fn list_rules(&self) -> Vec<PolicyRule> {
        self.config.read().unwrap().rules.clone()
    }

    pub fn add_rule(&self, rule: PolicyRule, persist: bool) -> DscrResult<()> {
        let mut cfg = self.config.write().unwrap();
        // Replace existing rule with the same id if present
        if let Some(existing) = cfg.rules.iter_mut().find(|r| r.id == rule.id) {
            *existing = rule;
        } else {
            cfg.rules.push(rule);
        }
        if persist {
            self.persist_locked(&cfg)?;
        }
        Ok(())
    }

    pub fn update_rule(
        &self,
        rule_id: &str,
        mut rule: PolicyRule,
        persist: bool,
    ) -> DscrResult<bool> {
        let mut cfg = self.config.write().unwrap();
        let Some(existing) = cfg.rules.iter_mut().find(|r| r.id == rule_id) else {
            return Ok(false);
        };
        rule.id = rule_id.to_string();
        *existing = rule;
        if persist {
            self.persist_locked(&cfg)?;
        }
        Ok(true)
    }

    pub fn remove_rule(&self, rule_id: &str, persist: bool) -> DscrResult<bool> {
        let mut cfg = self.config.write().unwrap();
        let before = cfg.rules.len();
        cfg.rules.retain(|r| r.id != rule_id);
        let removed = cfg.rules.len() < before;
        if removed && persist {
            self.persist_locked(&cfg)?;
        }
        Ok(removed)
    }

    fn persist_locked(&self, cfg: &PolicyConfig) -> DscrResult<()> {
        if let Some(ref p) = self.config_path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let serialized = toml::to_string_pretty(cfg)
                .map_err(|e| DscrError::Storage(format!("serialize policy: {e}")))?;
            fs::write(p, serialized)
                .map_err(|e| DscrError::Storage(format!("write policy {}: {e}", p.display())))?;
        }
        Ok(())
    }

    pub fn evaluate_execute(
        &self,
        principal: &Principal,
        workspace: &str,
        command: &[String],
        interactive: bool,
    ) -> PolicyDecision {
        let cfg = self.config.read().unwrap();
        let joined = command.join(" ");

        // Precedence: explicit Deny > explicit Ask > explicit Allow > default
        let mut best_ask: Option<PolicyDecision> = None;
        let mut best_allow: Option<PolicyDecision> = None;

        for rule in &cfg.rules {
            if !rule_matches(rule, principal, workspace, command, &joined, interactive) {
                continue;
            }
            let required_wrapper = rule
                .require_wrapper
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|id| WrapperRequest {
                    id: id.to_string(),
                    args: rule.require_wrapper_args.clone(),
                });
            let decision = PolicyDecision {
                effect: rule.effect,
                matched_rule: rule.id.clone(),
                reason: rule
                    .reason
                    .clone()
                    .unwrap_or_else(|| format!("Matched policy rule '{}'", rule.id)),
                required_wrapper,
            };
            match rule.effect {
                PolicyEffect::Deny => return decision,
                PolicyEffect::Ask => {
                    if best_ask.is_none() {
                        best_ask = Some(decision);
                    }
                }
                PolicyEffect::Allow => {
                    if best_allow.is_none() {
                        best_allow = Some(decision);
                    }
                }
            }
        }

        if let Some(d) = best_ask {
            return d;
        }
        if let Some(d) = best_allow {
            return d;
        }

        let effect = match principal.kind {
            PrincipalKind::Human | PrincipalKind::System => cfg.defaults.human_execute,
            PrincipalKind::Agent => cfg.defaults.agent_execute,
        };
        PolicyDecision {
            effect,
            matched_rule: "default".into(),
            reason: match effect {
                PolicyEffect::Allow => "Allowed by default policy".into(),
                PolicyEffect::Ask => "Requires human approval under default agent policy".into(),
                PolicyEffect::Deny => "Denied by default policy".into(),
            },
            required_wrapper: None,
        }
    }

    pub fn evaluate_signal(
        &self,
        principal: &Principal,
        owner_principal_id: &str,
    ) -> PolicyDecision {
        let cfg = self.config.read().unwrap();
        if principal.is_human() {
            return PolicyDecision {
                effect: cfg.defaults.human_signal_any,
                matched_rule: "default:human_signal_any".into(),
                reason: "Humans may signal any supervised execution".into(),
                required_wrapper: None,
            };
        }
        let is_owner = principal.id == owner_principal_id;
        let effect = if is_owner {
            cfg.defaults.agent_signal_own
        } else {
            cfg.defaults.agent_signal_other
        };
        PolicyDecision {
            effect,
            matched_rule: if is_owner {
                "default:agent_signal_own".into()
            } else {
                "default:agent_signal_other".into()
            },
            reason: if is_owner {
                "Agent may signal its own execution".into()
            } else {
                format!("Signalling another principal's ({owner_principal_id}) execution requires approval")
            },
            required_wrapper: None,
        }
    }

    pub fn redact_env_map(&self, env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let cfg = self.config.read().unwrap();
        let mut out = BTreeMap::new();
        for (k, v) in env {
            if is_secret_key(k, &cfg.secret_env_patterns) {
                let mut h = Sha256::new();
                h.update(v.as_bytes());
                let digest = hex::encode(h.finalize());
                out.insert(k.clone(), format!("[REDACTED:sha256:{}]", &digest[..8]));
            } else {
                out.insert(k.clone(), v.clone());
            }
        }
        out
    }

    pub fn is_workspace_policy_trusted(&self, workspace: &Path) -> bool {
        let cfg = self.config.read().unwrap();
        let ws = workspace.to_string_lossy();
        cfg.trusted_workspace_policies
            .iter()
            .any(|p| glob_match(p, &ws))
    }
}

fn rule_matches(
    rule: &PolicyRule,
    principal: &Principal,
    workspace: &str,
    command: &[String],
    joined: &str,
    interactive: bool,
) -> bool {
    if !rule.principals.is_empty() && !rule.principals.iter().any(|p| glob_match(p, &principal.id))
    {
        return false;
    }
    if !rule.workspaces.is_empty() && !rule.workspaces.iter().any(|w| glob_match(w, workspace)) {
        return false;
    }
    if let Some(req_int) = rule.interactive {
        if req_int != interactive {
            return false;
        }
    }
    let has_prefix = !rule.command_prefix.is_empty();
    let has_regex = rule.command_regex.is_some();
    if has_prefix || has_regex {
        let prefix_ok = has_prefix
            && rule.command_prefix.iter().any(|pref| {
                command.len() >= pref.len() && pref.iter().zip(command.iter()).all(|(a, b)| a == b)
            });
        let regex_ok = rule
            .command_regex
            .as_deref()
            .and_then(|pat| Regex::new(pat).ok())
            .is_some_and(|re| re.is_match(joined));
        if !prefix_ok && !regex_ok {
            return false;
        }
    }
    true
}

fn is_secret_key(key: &str, patterns: &[String]) -> bool {
    let upper = key.to_ascii_uppercase();
    patterns
        .iter()
        .any(|p| glob_match(&p.to_ascii_uppercase(), &upper))
}

fn glob_match(pattern: &str, text: &str) -> bool {
    Glob::new(pattern)
        .ok()
        .map(|g| g.compile_matcher().is_match(text))
        .unwrap_or(pattern == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deny_beats_allow_and_redacts_secrets() {
        let engine = PolicyEngine::new(PolicyConfig::default(), None);
        let agent = Principal::agent("claude", Some("s1".into()));
        let human = Principal::human("andrew");

        let d1 = engine.evaluate_execute(
            &agent,
            "/ws",
            &["rm".into(), "-rf".into(), "/".into()],
            false,
        );
        assert_eq!(d1.effect, PolicyEffect::Deny);

        let d2 = engine.evaluate_execute(&agent, "/ws", &["git".into(), "status".into()], false);
        assert_eq!(d2.effect, PolicyEffect::Allow);

        let d3 = engine.evaluate_execute(
            &agent,
            "/ws",
            &["bash".into(), "-c".into(), "echo hi".into()],
            false,
        );
        assert_eq!(d3.effect, PolicyEffect::Ask);

        let d4 = engine.evaluate_execute(&human, "/ws", &["cargo".into(), "test".into()], false);
        assert_eq!(d4.effect, PolicyEffect::Allow);

        let mut env = BTreeMap::new();
        env.insert("OPENAI_API_KEY".into(), "sk-secret-123".into());
        env.insert("RUST_LOG".into(), "info".into());
        let redacted = engine.redact_env_map(&env);
        assert!(redacted["OPENAI_API_KEY"].starts_with("[REDACTED:sha256:"));
        assert_eq!(redacted["RUST_LOG"], "info");
    }

    #[test]
    fn ownership_signal_policy() {
        let engine = PolicyEngine::new(PolicyConfig::default(), None);
        let a1 = Principal::agent("claude", Some("1".into()));
        let a2 = Principal::agent("cursor", Some("2".into()));
        let h = Principal::human("andrew");

        assert_eq!(
            engine.evaluate_signal(&a1, &a1.id).effect,
            PolicyEffect::Allow
        );
        assert_eq!(
            engine.evaluate_signal(&a2, &a1.id).effect,
            PolicyEffect::Ask
        );
        assert_eq!(
            engine.evaluate_signal(&h, &a1.id).effect,
            PolicyEffect::Allow
        );
    }
}
