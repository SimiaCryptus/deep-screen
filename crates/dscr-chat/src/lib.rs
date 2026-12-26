use anyhow::{Context, Result};
use dscr_core::{new_id, now_ms, ChatMessageRecord, ChatSession, Principal};
use dscr_graph::Engine;
use dscr_mcp::{invoke_tool, tool_specs, wait_for_operation_settlement};
use genai::adapter::AdapterKind;
use genai::chat::{ChatMessage, ChatRequest, Tool, ToolResponse};
use genai::resolver::ProviderConfig;
use genai::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub provider: String,
    pub env_var: String,
    pub configured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatStreamEvent {
    Status {
        message: String,
    },
    TextDelta {
        text: String,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments: Value,
    },
    ToolResult {
        call_id: String,
        name: String,
        result: Value,
        is_error: bool,
        linked_op_id: Option<String>,
    },
    ApprovalRequired {
        approval_id: String,
        op_id: Option<String>,
        tool_name: String,
        command: Vec<String>,
        reason: String,
    },
    Error {
        message: String,
    },
    Done,
}

/// Detect which `genai` providers have environment credentials configured.
pub fn discover_providers() -> Vec<ProviderStatus> {
    let specs: [(&str, &str); 7] = [
        ("anthropic", "ANTHROPIC_API_KEY"),
        ("gemini", "GEMINI_API_KEY"),
        ("openai", "OPENAI_API_KEY"),
        ("groq", "GROQ_API_KEY"),
        ("deepseek", "DEEPSEEK_API_KEY"),
        ("xai", "XAI_API_KEY"),
        ("ollama", "OLLAMA_HOST"),
    ];
    specs
        .into_iter()
        .map(|(provider, env_var)| ProviderStatus {
            provider: provider.to_string(),
            env_var: env_var.to_string(),
            configured: std::env::var(env_var).is_ok_and(|v| !v.trim().is_empty()),
        })
        .collect()
}

pub fn adapter_kind_for(provider: &str) -> Option<AdapterKind> {
    match provider.to_ascii_lowercase().as_str() {
        "anthropic" => Some(AdapterKind::Anthropic),
        "gemini" => Some(AdapterKind::Gemini),
        "openai" => Some(AdapterKind::OpenAI),
        "groq" => Some(AdapterKind::Groq),
        "deepseek" => Some(AdapterKind::DeepSeek),
        "xai" => Some(AdapterKind::Xai),
        "ollama" => Some(AdapterKind::Ollama),
        _ => None,
    }
}

type ModelCacheMap = HashMap<String, (Instant, Vec<String>)>;
static MODEL_CACHE: OnceLock<Mutex<ModelCacheMap>> = OnceLock::new();
const MODEL_CACHE_TTL: Duration = Duration::from_secs(300);

/// Dynamically query live available model names from the provider API via `genai::Client::all_model_names`.
pub async fn list_provider_models(provider: &str, force_refresh: bool) -> Result<Vec<String>> {
    let key = provider.to_ascii_lowercase();
    let cache = MODEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if !force_refresh {
        if let Ok(guard) = cache.lock() {
            if let Some((fetched_at, models)) = guard.get(&key) {
                if fetched_at.elapsed() < MODEL_CACHE_TTL {
                    return Ok(models.clone());
                }
            }
        }
    }

    let kind = adapter_kind_for(&key)
        .with_context(|| format!("unsupported genai provider '{provider}'"))?;
    let client = Client::new().context("failed to initialize genai client")?;
    let mut models = client
        .all_model_names(kind, ProviderConfig::default())
        .await
        .with_context(|| format!("failed to fetch live models from provider '{provider}'"))?;
    models.sort();
    models.dedup();
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, (Instant::now(), models.clone()));
    }
    Ok(models)
}

/// Convert `dscr-mcp`'s canonical tool catalog 1:1 into `genai::chat::Tool` definitions.
pub fn build_genai_tools() -> Vec<Tool> {
    tool_specs()
        .into_iter()
        .map(|spec| {
            Tool::new(spec.name)
                .with_description(spec.description)
                .with_schema(spec.input_schema)
        })
        .collect()
}

pub fn create_session(
    engine: &Arc<Engine>,
    workspace: String,
    title: Option<String>,
    provider: String,
    model: String,
) -> Result<ChatSession> {
    let ts = now_ms();
    let session = ChatSession {
        id: new_id("chat"),
        workspace,
        title: title.unwrap_or_else(|| "Workspace Assistant".into()),
        provider,
        model,
        created_at_ms: ts,
        updated_at_ms: ts,
    };
    engine.store.create_chat_session(&session)?;
    Ok(session)
}

/// Execute one user turn in a persistent chat session with bounded in-process MCP tool calling.
pub async fn run_chat_turn<F>(
    engine: &Arc<Engine>,
    session_id: &str,
    user_text: &str,
    max_tool_turns: usize,
    cancel: CancellationToken,
    mut on_event: F,
) -> Result<String>
where
    F: FnMut(ChatStreamEvent) + Send,
{
    let session = engine.store.get_chat_session(session_id)?;
    let mut history = engine.store.list_chat_messages(session_id)?;
    let mut next_seq = history.last().map(|m| m.seq + 1).unwrap_or(1);

    // Persist user message
    let user_rec = ChatMessageRecord {
        id: new_id("msg"),
        session_id: session.id.clone(),
        seq: next_seq,
        role: "user".into(),
        content: json!({ "text": user_text }),
        tool_calls: None,
        tool_call_id: None,
        linked_op_id: None,
        created_at_ms: now_ms(),
    };
    next_seq += 1;
    engine.store.append_chat_message(&user_rec)?;
    history.push(user_rec);

    let principal = Principal::agent("dscr-chat", Some(session.id.clone()));

    // Ground the assistant with a fresh inspect_environment snapshot scoped to this agent session
    let env_summary = engine
        .inspect_environment(&principal, &session.workspace, true)
        .map(|s| serde_json::to_string_pretty(&s).unwrap_or_default())
        .unwrap_or_else(|_| "{}".into());

    let system_prompt = format!(
        "You are the built-in Deep Screen operational assistant for workspace `{ws}`.\n\
         You have direct access to Deep Screen's MCP tools (`inspect_environment`, `submit_operation`, \
         `attach_continuation`, `wait_for_operation`, `poll_events`, `get_execution_logs`, \
         `signal_execution`, `send_input`, `cancel_operation`, `get_graph`).\n\
         All commands you submit are governed by Deep Screen's policy engine and audit log. \
         When you call `submit_operation`, Deep Screen automatically pauses for human approval (if required) \
         and waits for short commands to finish, returning the final state and stdout/stderr directly in the tool result. \
         For long-running commands, use `wait_for_operation` or `poll_events`.\n\n\
         Current workspace environment snapshot:\n```json\n{env_summary}\n```",
        ws = session.workspace
    );

    let mut messages = vec![ChatMessage::system(system_prompt)];
    for m in &history {
        let text = m
            .content
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| m.content.to_string());
        match m.role.as_str() {
            "user" => messages.push(ChatMessage::user(text)),
            "assistant" => messages.push(ChatMessage::assistant(text)),
            _ => {}
        }
    }

    let tools = build_genai_tools();
    let client = Client::new().context("failed to initialize genai client")?;
    let mut chat_req = ChatRequest::new(messages).with_tools(tools);

    on_event(ChatStreamEvent::Status {
        message: format!("Thinking with {} ({})...", session.model, session.provider),
    });

    let max_turns = max_tool_turns.clamp(1, 16);
    let mut final_text = String::new();

    for _turn in 0..max_turns {
        if cancel.is_cancelled() {
            let cancel_msg = "Cancelled by user".to_string();
            let err_rec = ChatMessageRecord {
                id: new_id("msg"),
                session_id: session.id.clone(),
                seq: next_seq,
                role: "error".into(),
                content: json!({ "text": cancel_msg }),
                tool_calls: None,
                tool_call_id: None,
                linked_op_id: None,
                created_at_ms: now_ms(),
            };
            let _ = engine.store.append_chat_message(&err_rec);
            on_event(ChatStreamEvent::Error {
                message: cancel_msg,
            });
            on_event(ChatStreamEvent::Done);
            return Ok(final_text);
        }

        let chat_res = client
            .exec_chat(&session.model, chat_req.clone(), None)
            .await
            .with_context(|| format!("genai chat call failed for model '{}'", session.model))?;

        let text = chat_res
            .texts()
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");

        let tool_calls = chat_res.tool_calls();
        if tool_calls.is_empty() {
            final_text = text.clone();
            if !text.is_empty() {
                on_event(ChatStreamEvent::TextDelta { text: text.clone() });
            }
            let asst_rec = ChatMessageRecord {
                id: new_id("msg"),
                session_id: session.id.clone(),
                seq: next_seq,
                role: "assistant".into(),
                content: json!({ "text": text }),
                tool_calls: None,
                tool_call_id: None,
                linked_op_id: None,
                created_at_ms: now_ms(),
            };
            engine.store.append_chat_message(&asst_rec)?;
            on_event(ChatStreamEvent::Done);
            return Ok(final_text);
        }

        // Preserve any assistant commentary emitted alongside tool calls.
        if !text.trim().is_empty() {
            on_event(ChatStreamEvent::TextDelta { text: text.clone() });
            let interim_rec = ChatMessageRecord {
                id: new_id("msg"),
                session_id: session.id.clone(),
                seq: next_seq,
                role: "assistant".into(),
                content: json!({ "text": text }),
                tool_calls: None,
                tool_call_id: None,
                linked_op_id: None,
                created_at_ms: now_ms(),
            };
            next_seq += 1;
            engine.store.append_chat_message(&interim_rec)?;
        }

        let owned_calls: Vec<_> = tool_calls.into_iter().cloned().collect();
        chat_req = chat_req.append_message(ChatMessage::from(owned_calls.clone()));

        for call in owned_calls {
            on_event(ChatStreamEvent::ToolCall {
                call_id: call.call_id.clone(),
                name: call.fn_name.clone(),
                arguments: call.fn_arguments.clone(),
            });

            let mut outcome =
                invoke_tool(engine, &principal, &call.fn_name, &call.fn_arguments).await;

            if let Some(ref apr_id) = outcome.approval_id {
                let cmd_vec: Vec<String> = outcome
                    .content
                    .pointer("/operation/spec/command")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let reason = outcome
                    .content
                    .pointer("/approval/reason")
                    .and_then(Value::as_str)
                    .unwrap_or("Requires human approval")
                    .to_string();

                on_event(ChatStreamEvent::ApprovalRequired {
                    approval_id: apr_id.clone(),
                    op_id: outcome.linked_op_id.clone(),
                    tool_name: call.fn_name.clone(),
                    command: cmd_vec,
                    reason,
                });
                on_event(ChatStreamEvent::Status {
                    message: format!(
                        "Waiting for human approval ({apr_id}) — approve or deny to resume automatically..."
                    ),
                });

                // Automatically wait for the human's decision AND execution settlement!
                if let Some(ref op_id) = outcome.linked_op_id {
                    if let Ok(settled) = wait_for_operation_settlement(
                        engine,
                        op_id,
                        120_000,
                        true,
                        16_384,
                        Some(&cancel),
                    )
                    .await
                    {
                        if let Some(obj) = outcome.content.as_object_mut() {
                            obj.insert("settled".into(), settled);
                        }
                    }
                }
            } else if matches!(
                call.fn_name.as_str(),
                "submit_operation" | "attach_continuation"
            ) && !outcome.is_error
            {
                let interactive = call
                    .fn_arguments
                    .get("interactive")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !interactive {
                    if let Some(ref op_id) = outcome.linked_op_id {
                        on_event(ChatStreamEvent::Status {
                            message: "Running command and waiting for output...".into(),
                        });
                        if let Ok(settled) = wait_for_operation_settlement(
                            engine,
                            op_id,
                            15_000,
                            true,
                            16_384,
                            Some(&cancel),
                        )
                        .await
                        {
                            if let Some(obj) = outcome.content.as_object_mut() {
                                obj.insert("settled".into(), settled);
                            }
                        }
                    }
                }
            }

            on_event(ChatStreamEvent::ToolResult {
                call_id: call.call_id.clone(),
                name: call.fn_name.clone(),
                result: outcome.content.clone(),
                is_error: outcome.is_error,
                linked_op_id: outcome.linked_op_id.clone(),
            });

            let tool_rec = ChatMessageRecord {
                id: new_id("msg"),
                session_id: session.id.clone(),
                seq: next_seq,
                role: "tool".into(),
                content: outcome.content.clone(),
                tool_calls: Some(json!({
                    "name": call.fn_name,
                    "arguments": call.fn_arguments,
                })),
                tool_call_id: Some(call.call_id.clone()),
                linked_op_id: outcome.linked_op_id.clone(),
                created_at_ms: now_ms(),
            };
            next_seq += 1;
            engine.store.append_chat_message(&tool_rec)?;

            let resp = ToolResponse::new(
                call.call_id,
                serde_json::to_string(&outcome.content).unwrap_or_default(),
            );
            chat_req = chat_req.append_message(ChatMessage::from(resp));
        }
    }

    // If all tool turns were exhausted without a final text-only turn, persist a summary note
    // so the conversation never silently drops the assistant's closing state.
    let exhausted_msg =
        "Reached the maximum number of tool turns for this request. Send a follow-up message to continue."
            .to_string();
    let asst_rec = ChatMessageRecord {
        id: new_id("msg"),
        session_id: session.id.clone(),
        seq: next_seq,
        role: "assistant".into(),
        content: json!({ "text": exhausted_msg }),
        tool_calls: None,
        tool_call_id: None,
        linked_op_id: None,
        created_at_ms: now_ms(),
    };
    engine.store.append_chat_message(&asst_rec)?;
    on_event(ChatStreamEvent::TextDelta {
        text: exhausted_msg.clone(),
    });
    on_event(ChatStreamEvent::Done);
    Ok(exhausted_msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genai_tools_mirror_mcp_catalog() {
        let mcp = tool_specs();
        let gtools = build_genai_tools();
        assert_eq!(mcp.len(), gtools.len());
        assert!(mcp.len() >= 9);
    }

    #[test]
    fn discover_providers_lists_all_known_providers() {
        let providers = discover_providers();
        assert!(providers.iter().any(|p| p.provider == "openai"));
        assert!(providers.iter().any(|p| p.provider == "anthropic"));
        assert!(providers.iter().any(|p| p.provider == "gemini"));
        assert!(providers.iter().any(|p| p.provider == "ollama"));
    }
}
