//! What leaves the Mac for one relayed request: a body rebuilt from an
//! allow list, never the request as Codex sent it.
//!
//! - Kept: the conversation (`input`), the instructions (oxbot's own
//!   prompt), the function tools oxbot gave the bot (never Codex's own,
//!   such as `apply_patch`: see [`offered`]), and `stream`.
//! - Set by oxbot: the model and its fallbacks, the provider's privacy
//!   rules, the longest answer, and `session_id`: oxbot's random id for
//!   the bot's conversation (a UUID that names no one, new with each
//!   conversation), so `OpenRouter` keeps every step on the provider that
//!   holds its cache from the first request on.
//! - Kept only when the model takes them: `tool_choice`,
//!   `parallel_tool_calls`, `temperature`, `top_p`, `reasoning` (and with
//!   it `include`).
//! - Everything else goes: `metadata`, `client_metadata` (Codex's
//!   installation, session, thread and turn ids), `user`,
//!   `safety_identifier`, `prompt_cache_key` (OpenRouter keeps a
//!   conversation on one provider for its cache without it), `store`,
//!   `previous_response_id`, `service_tier`, `prompt`, `text`, and any
//!   field this list doesn't know.
//! - Message and tool-output items lose their ids (Codex makes them; the
//!   provider needs only `call_id` to pair a call with its result).
//! - What came before the person's latest message is trimmed
//!   ([`hide_earlier_results`]): long tool results keep their first line,
//!   pictures and reasoning go. Codex keeps everything; only what's sent
//!   is smaller.
//!
//! Headers are never copied: the forwarded request carries only the key,
//! the content type and a fixed User-Agent ([`oxbot_llm::RELAY_USER_AGENT`]).

use oxbot_loop::gateway::Attempt;
use serde_json::{Map, Value, json};

/// Fields always kept, as Codex sent them.
const KEPT: [&str; 3] = ["input", "instructions", "stream"];

/// Optional fields, kept only when the model takes the named parameter
/// (or nothing is known about the model).
const OPTIONAL: [(&str, &str); 6] = [
    ("tool_choice", "tool_choice"),
    ("parallel_tool_calls", "parallel_tool_calls"),
    ("temperature", "temperature"),
    ("top_p", "top_p"),
    ("reasoning", "reasoning"),
    ("include", "reasoning"),
];

/// Input item types whose `id` Codex wrote itself.
const OWN_IDS: [&str; 2] = ["message", "function_call_output"];

/// The function tools in `request` that are oxbot's (named in `tools`, as
/// Codex knows them), in order: the only ones offered to the model, and
/// the only ones its answer may call (see [`crate::calls`]).
#[must_use]
pub fn offered(request: &Map<String, Value>, tools: &[String]) -> Vec<String> {
    request
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| t.get("type").and_then(Value::as_str) == Some("function"))
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .filter(|name| tools.iter().any(|t| t == name))
        .map(str::to_owned)
        .collect()
}

/// Whether a Responses request carries a picture (an `input_image` part
/// anywhere in its input).
#[must_use]
pub fn has_images(request: &Map<String, Value>) -> bool {
    fn any(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                m.get("type").and_then(Value::as_str) == Some("input_image") || m.values().any(any)
            }
            Value::Array(a) => a.iter().any(any),
            _ => false,
        }
    }
    request.get("input").is_some_and(any)
}

/// The body to send for `request` on `attempt`, offering only oxbot's
/// `tools` (see [`offered`]), as part of the conversation `session`.
#[must_use]
pub fn outgoing(
    request: &Map<String, Value>,
    attempt: &Attempt,
    tools: &[String],
    session: Option<&str>,
) -> Map<String, Value> {
    let takes = |param: &str| {
        attempt
            .supported
            .as_ref()
            .is_none_or(|list| list.iter().any(|p| p == param))
    };
    let mut out = Map::new();
    out.insert("model".into(), Value::String(attempt.model.clone()));
    if !attempt.fallbacks.is_empty() {
        let models: Vec<&str> = std::iter::once(attempt.model.as_str())
            .chain(attempt.fallbacks.iter().map(String::as_str))
            .collect();
        out.insert("models".into(), json!(models));
    }
    for key in KEPT {
        if let Some(v) = request.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    if let Some(Value::Array(input)) = out.get_mut("input") {
        hide_earlier_results(input);
        for item in input.iter_mut() {
            if let Some(map) = item.as_object_mut()
                && map
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| OWN_IDS.contains(&t))
            {
                map.remove("id");
            }
        }
    }
    if let Some(Value::Array(sent)) = request.get("tools") {
        let ours = offered(request, tools);
        let kept: Vec<Value> = sent
            .iter()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("function"))
            .filter(|t| {
                t.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| ours.iter().any(|o| o == name))
            })
            .cloned()
            .collect();
        if !kept.is_empty() {
            out.insert("tools".into(), Value::Array(kept));
        }
    }
    let has_tools = out.contains_key("tools");
    for (key, param) in OPTIONAL {
        let tool_field = matches!(key, "tool_choice" | "parallel_tool_calls");
        if let Some(v) = request.get(key)
            && takes(param)
            && (has_tools || !tool_field)
        {
            // One call at a time: bots share one browser, and two pages
            // opened at once leave the next look on the wrong tab.
            let v = if key == "parallel_tool_calls" {
                json!(false)
            } else {
                v.clone()
            };
            out.insert(key.into(), v);
        }
    }
    if takes("max_tokens") {
        out.insert("max_output_tokens".into(), json!(attempt.max_tokens));
    }
    if let Some(prefs) = &attempt.provider {
        out.insert(
            "provider".into(),
            serde_json::to_value(prefs).unwrap_or(Value::Null),
        );
    }
    if let Some(session) = session.filter(|s| !s.is_empty() && s.len() <= MAX_SESSION_ID) {
        out.insert("session_id".into(), Value::String(session.to_owned()));
    }
    out
}

/// The longest `session_id` `OpenRouter` takes.
const MAX_SESSION_ID: usize = 256;

/// A tool result from before the latest message longer than this is
/// hidden (all but its first line).
const EARLIER_RESULT_CHARS: usize = 1_000;
/// The most of a hidden result's first line that's kept.
const EARLIER_FIRST_LINE: usize = 200;

/// Trims what came before the person's latest message, which the bot has
/// already answered: every tool result longer than
/// [`EARLIER_RESULT_CHARS`] keeps only its first line (a page's address
/// and title), pictures become a note, and reasoning items go.
///
/// Every browser step returns the page again, so a weeks-old bot's
/// requests are mostly old pages. The latest message's own steps are
/// never touched, and the same input always comes out the same, so the
/// provider's cache holds within a message and is lost only from the
/// previous message on, when a new one starts.
pub fn hide_earlier_results(input: &mut Vec<Value>) {
    let Some(latest) = input.iter().rposition(|item| {
        item.get("type").and_then(Value::as_str) == Some("message")
            && item.get("role").and_then(Value::as_str) == Some("user")
    }) else {
        return;
    };
    let mut index = 0;
    input.retain(|item| {
        let keep = index >= latest || item.get("type").and_then(Value::as_str) != Some("reasoning");
        index += 1;
        keep
    });
    let latest = input
        .iter()
        .rposition(|item| {
            item.get("type").and_then(Value::as_str) == Some("message")
                && item.get("role").and_then(Value::as_str) == Some("user")
        })
        .unwrap_or(0);
    for item in &mut input[..latest] {
        let Some(map) = item.as_object_mut() else {
            continue;
        };
        if map.get("type").and_then(Value::as_str) != Some("function_call_output") {
            continue;
        }
        if let Some(hidden) = map.get("output").and_then(hidden_output) {
            map.insert("output".into(), Value::String(hidden));
        }
    }
}

/// What an earlier tool result is sent as, if it's hidden.
fn hidden_output(output: &Value) -> Option<String> {
    let (text, pictures) = match output {
        Value::String(text) => (text.clone(), 0),
        Value::Array(parts) => {
            let mut text = String::new();
            let mut pictures = 0;
            for part in parts {
                match part.get("type").and_then(Value::as_str) {
                    Some("input_image") => pictures += 1,
                    _ => {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            text.push_str(t);
                        }
                    }
                }
            }
            (text, pictures)
        }
        _ => return None,
    };
    let long = text.chars().count() > EARLIER_RESULT_CHARS;
    if !long && pictures == 0 {
        return None;
    }
    let first: String = text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(EARLIER_FIRST_LINE)
        .collect();
    let mut note = first;
    if !note.is_empty() {
        note.push('\n');
    }
    note.push_str("[oxbot: ");
    if long {
        note.push_str("the rest of this result from an earlier message is hidden");
        if pictures > 0 {
            note.push_str(", with its pictures");
        }
    } else {
        note.push_str("a picture from an earlier message is hidden");
    }
    note.push_str(". Run the tool again if you need it.]");
    Some(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_anywhere_in_the_input_is_seen() {
        let with = json!({"input": [{"type": "function_call_output", "output": [
            {"type": "input_text", "text": "a picture"},
            {"type": "input_image", "image_url": "data:image/jpeg;base64,AA=="}
        ]}]});
        let without = json!({"input": [{"type": "message", "content": "input_image"}]});
        assert!(has_images(with.as_object().unwrap()));
        assert!(!has_images(without.as_object().unwrap()));
    }
    use oxbot_llm::ProviderPrefs;

    /// A request as Codex 0.148 sent it (captured against a stand-in).
    fn codex_request() -> Map<String, Value> {
        let v = json!({
            "model": "e2e/model:free",
            "instructions": "You are \"Scout\", a bot running inside oxbot.",
            "input": [
                {"type": "message", "id": "msg_01a1", "role": "user",
                 "content": [{"type": "input_text", "text": "[Sam] search jobs"}]},
                {"type": "function_call", "id": "fc_1", "call_id": "call_1",
                 "name": "mcp__chrome-devtools__navigate_page", "arguments": "{}"},
                {"type": "function_call_output", "id": "fco_01a1", "call_id": "call_1",
                 "output": "<web_page url=\"https://jobs.example.com/\">Jobs</web_page>"}
            ],
            "tools": [
                {"type": "function", "name": "mcp__chrome-devtools__navigate_page",
                 "description": "Go", "strict": false, "parameters": {"type": "object"}},
                {"type": "web_search"},
                {"type": "custom", "name": "apply_patch", "description": "Edit files"},
                {"type": "function", "name": "exec_command", "description": "Run",
                 "parameters": {"type": "object"}}
            ],
            "tool_choice": "auto",
            "parallel_tool_calls": true,
            "reasoning": {"summary": "auto"},
            "store": false,
            "stream": true,
            "include": ["reasoning.encrypted_content"],
            "prompt_cache_key": "01a1a7a1-952f-7331-9a6f-c38e16705784",
            "client_metadata": {"session_id": "01a1", "x-codex-turn-metadata":
                "{\"installation_id\":\"01ff536e\"}"},
            "metadata": {"user": "sam"},
            "user": "sam",
            "safety_identifier": "x",
            "service_tier": "flex",
            "previous_response_id": "resp_1",
            "text": {"verbosity": "low"},
            "something_new": 1
        });
        v.as_object().unwrap().clone()
    }

    /// oxbot's tools in [`codex_request`].
    fn ours() -> Vec<String> {
        vec!["mcp__chrome-devtools__navigate_page".to_owned()]
    }

    fn attempt(supported: Option<&[&str]>) -> Attempt {
        Attempt {
            model: "e2e/tool-model:free".into(),
            fallbacks: vec!["e2e/backup:free".into()],
            max_tokens: 4096,
            supported: supported.map(|s| s.iter().map(|p| (*p).to_owned()).collect()),
            provider: Some(ProviderPrefs::private_bot()),
            free: true,
        }
    }

    #[test]
    fn nothing_identifying_leaves_and_oxbot_picks_the_model() {
        let out = outgoing(
            &codex_request(),
            &attempt(Some(&["tools", "tool_choice", "max_tokens"])),
            &ours(),
            None,
        );
        let text = Value::Object(out.clone()).to_string();
        for gone in [
            "prompt_cache_key",
            "client_metadata",
            "metadata",
            "\"user\":",
            "safety_identifier",
            "service_tier",
            "previous_response_id",
            "\"store\"",
            "installation_id",
            "01a1a7a1",
            "msg_01a1",
            "fco_01a1",
            "verbosity",
            "something_new",
            "web_search",
            "reasoning",
            "parallel_tool_calls",
            "e2e/model:free",
            "apply_patch",
            "exec_command",
        ] {
            assert!(!text.contains(gone), "{gone} left: {text}");
        }
        assert_eq!(out["model"], "e2e/tool-model:free");
        assert_eq!(
            out["models"],
            json!(["e2e/tool-model:free", "e2e/backup:free"])
        );
        assert_eq!(out["max_output_tokens"], 4096);
        assert_eq!(out["tool_choice"], "auto");
        assert_eq!(out["provider"]["data_collection"], "deny");
        assert_eq!(out["stream"], true);
        // The call and its result still pair up.
        assert_eq!(out["input"][1]["call_id"], "call_1");
        assert_eq!(out["input"][2]["call_id"], "call_1");
        assert_eq!(out["input"][1]["id"], "fc_1");
        assert_eq!(out["tools"].as_array().unwrap().len(), 1);
        let keys: Vec<&str> = out.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "input",
                "instructions",
                "max_output_tokens",
                "model",
                "models",
                "provider",
                "stream",
                "tool_choice",
                "tools"
            ]
        );
    }

    #[test]
    fn an_unknown_model_gets_the_optional_fields_but_never_the_ids() {
        let out = outgoing(&codex_request(), &attempt(None), &ours(), None);
        assert_eq!(out["reasoning"], json!({"summary": "auto"}));
        assert_eq!(out["parallel_tool_calls"], false, "one call at a time");
        assert!(!out.contains_key("prompt_cache_key"));
        assert!(!out.contains_key("client_metadata"));
    }

    #[test]
    fn only_oxbots_own_tools_are_offered() {
        let request = codex_request();
        assert_eq!(offered(&request, &ours()), ours());
        // Codex's own tools never, even as functions.
        let wanted = vec!["exec_command".to_owned(), "apply_patch".to_owned()];
        assert_eq!(offered(&request, &wanted), ["exec_command"]);
        let out = outgoing(&request, &attempt(None), &[], None);
        assert!(!out.contains_key("tools"), "no tools of oxbot's: none");
        assert!(!out.contains_key("tool_choice") && !out.contains_key("parallel_tool_calls"));
    }

    #[test]
    fn the_conversation_gets_oxbots_own_session_id_never_codexs() {
        let session = "7477e9cb-b726-4b4e-a5d0-35b3e6776a48";
        let out = outgoing(&codex_request(), &attempt(None), &ours(), Some(session));
        assert_eq!(out["session_id"], session);
        let text = Value::Object(out).to_string();
        // Codex's own ids (installation, thread) still never leave.
        assert!(
            !text.contains("01a1a7a1") && !text.contains("client_metadata"),
            "{text}"
        );
        // None, empty or too long: no session id.
        for none in [None, Some(""), Some(&*"x".repeat(257))] {
            let out = outgoing(&codex_request(), &attempt(None), &ours(), none);
            assert!(!out.contains_key("session_id"));
        }
    }

    #[test]
    fn results_before_the_latest_message_are_trimmed_and_the_latest_kept() {
        let page = format!(
            "<web_page url=\"https://shop.example.com/cart\">\n{}",
            "row\n".repeat(400)
        );
        let mut input = vec![
            json!({"type": "message", "role": "user", "content": "find milk"}),
            json!({"type": "reasoning", "summary": [], "encrypted_content": "abc"}),
            json!({"type": "function_call", "call_id": "c1", "name": "click", "arguments": "{}"}),
            json!({"type": "function_call_output", "call_id": "c1", "output": page.clone()}),
            json!({"type": "function_call", "call_id": "c2", "name": "grocery_list", "arguments": "{}"}),
            json!({"type": "function_call_output", "call_id": "c2", "output": "milk, eggs"}),
            json!({"type": "function_call_output", "call_id": "c3", "output": [
                {"type": "input_text", "text": "screenshot"},
                {"type": "input_image", "image_url": "data:image/jpeg;base64,AA=="}]}),
            json!({"type": "message", "role": "assistant", "content": "Milk is $4."}),
            json!({"type": "message", "role": "user", "content": "and bread?"}),
            json!({"type": "reasoning", "summary": [], "encrypted_content": "def"}),
            json!({"type": "function_call", "call_id": "c4", "name": "click", "arguments": "{}"}),
            json!({"type": "function_call_output", "call_id": "c4", "output": page.clone()}),
        ];
        let mut again = input.clone();
        hide_earlier_results(&mut input);
        // The earlier reasoning went; the latest message's stayed.
        let reasoning: Vec<&Value> = input.iter().filter(|i| i["type"] == "reasoning").collect();
        assert_eq!(reasoning.len(), 1);
        assert_eq!(reasoning[0]["encrypted_content"], "def");
        // The earlier page keeps its first line and says it's hidden.
        let earlier = input
            .iter()
            .find(|i| i["call_id"] == "c1" && i["type"] == "function_call_output")
            .unwrap();
        let text = earlier["output"].as_str().unwrap();
        assert!(
            text.starts_with("<web_page url=\"https://shop.example.com/cart\">\n[oxbot:"),
            "{text}"
        );
        assert!(text.len() < 200, "{text}");
        // A short result stays as it was; a picture becomes a note.
        assert!(input.iter().any(|i| i["output"] == "milk, eggs"));
        let shot = input.iter().find(|i| i["call_id"] == "c3").unwrap();
        assert!(
            shot["output"]
                .as_str()
                .unwrap()
                .contains("a picture from an earlier message is hidden")
        );
        // The latest message's own page is whole.
        let latest = input
            .iter()
            .find(|i| i["call_id"] == "c4" && i["type"] == "function_call_output")
            .unwrap();
        assert_eq!(latest["output"], Value::String(page));
        // The same input always comes out the same (the cache needs it).
        hide_earlier_results(&mut again);
        assert_eq!(input, again);
        let mut twice = input.clone();
        hide_earlier_results(&mut twice);
        assert_eq!(input, twice, "trimming twice changes nothing");
    }

    #[test]
    fn a_first_message_has_nothing_earlier_to_trim() {
        let mut input = vec![
            json!({"type": "message", "role": "user", "content": "hi"}),
            json!({"type": "reasoning", "summary": []}),
            json!({"type": "function_call_output", "call_id": "c1", "output": "x".repeat(5_000)}),
        ];
        let before = input.clone();
        hide_earlier_results(&mut input);
        assert_eq!(input, before);
    }
}
