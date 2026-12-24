//! The link to the agent programs: what each language's messages become, what is done with broken, huge and unknown ones,
//! that every permission question ends in a no unless the person says yes, and what the chat shows when a program is
//! missing, refused, too old, signed out or gone. The programs are stand-ins ([`FakeAgent`]); nothing here starts a real one.
use crate::common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::fake_agent::{
    ANTIGRAVITY_EXE, CLAUDE_EXE, FakeAgent, FakeAgentSpawner, FakePrograms, Start, Step as Do, Who,
};
use common::*;
use ovs_core::agent_link::acp::AcpLink;
use ovs_core::agent_link::antigravity;
use ovs_core::agent_link::claude::{self, ClaudeLink};
use ovs_core::agent_link::codex::{self, CodexLink};
use ovs_core::agent_link::lines::JsonLines;
use ovs_core::agent_link::program::{Maker, Problem, Reason};
use ovs_core::agent_link::session::remove_old_adapters;
use ovs_core::agent_link::status::{SignInState, claude_sign_in, codex_sign_in};
use ovs_core::agent_link::{
    ALLOW_ALWAYS, ALLOW_ONCE, Event, Link, ModelChoice, Open, REJECT_ONCE, SignIn, SignedIn,
    ToolServer, ovs_tool,
};
use ovs_core::chat::{ChatHub, ChatState, EntryRole, PromptOrigin};
use ovs_core::secrets::{MemorySecrets, Secrets};
use ovs_core::settings::{ClaudeAuth, Settings, save_settings};
use serde_json::{Value, json};

// --- lines ---------------------------------------------------------------------------------------------------------

fn lines(text: impl Into<Vec<u8>>, max: usize) -> JsonLines {
    JsonLines::with_limit(Box::new(std::io::Cursor::new(text.into())), max)
}

#[tokio::test]
async fn broken_lines_are_skipped_and_the_rest_is_read() {
    let text =
        b"{\"a\":1}\r\n\n   \nnot json\n[1,2]\n\"text\"\n{\"b\":\n\xff\xfe\n{\"c\":3}".to_vec();
    let mut l = lines(text, 1000);
    assert_eq!(l.next().await, Some(json!({ "a": 1 })));
    assert_eq!(
        l.next().await,
        Some(json!({ "c": 3 })),
        "the last line needs no line end"
    );
    assert_eq!(l.next().await, None);
    assert_eq!(l.skipped(), 5, "empty lines are not counted");
}

#[tokio::test]
async fn a_line_too_long_is_thrown_away_not_kept() {
    let mut text = b"{\"a\":\"".to_vec();
    text.extend(vec![b'x'; 300_000]);
    text.extend(b"\"}\n{\"ok\":true}\n");
    let mut l = lines(text, 1000);
    assert_eq!(l.next().await, Some(json!({ "ok": true })));
    assert_eq!(l.next().await, None);
    assert_eq!(l.skipped(), 1);
}

#[tokio::test]
async fn deep_nesting_is_refused() {
    let mut text = vec![b'['; 200_000];
    text.extend(b"\n{\"a\":");
    text.extend(vec![b'['; 200_000]);
    text.extend(b"\n{\"ok\":true}\n");
    let mut l = lines(text, 1 << 20);
    assert_eq!(l.next().await, Some(json!({ "ok": true })));
    assert_eq!(l.skipped(), 2);
}

// --- the three languages, message by message -----------------------------------------------------------------------

fn open(resume: Option<&str>) -> Open {
    Open {
        dir: "C:/내 영상".into(),
        resume: resume.map(str::to_string),
        guide: "the guide".into(),
        model: None,
        effort: None,
        tools: ToolServer {
            command: "C:/프로그램/ovs.exe".into(),
            args: vec!["mcp".into()],
            env: vec![("OVS_HOME".into(), "C:/홈".into())],
        },
    }
}

fn events(l: &mut dyn Link, m: Value) -> Vec<Event> {
    l.receive(&m).events
}

fn ask_of(e: Vec<Event>) -> ovs_core::agent_link::Ask {
    match e.into_iter().next() {
        Some(Event::Ask(a)) => a,
        other => panic!("not a question: {other:?}"),
    }
}

/// Ready, with a turn running.
fn claude_working() -> ClaudeLink {
    let mut l = ClaudeLink::new(false, false);
    let first = l.open();
    assert_eq!(first[0]["request"]["subtype"], "initialize");
    let e = events(
        &mut l,
        json!({ "type": "control_response", "response": { "subtype": "success",
        "request_id": first[0]["request_id"], "response": { "account": { "subscriptionType": "max" } } } }),
    );
    assert_eq!(e, vec![Event::Ready]);
    l.prompt("go");
    l
}

fn can_use(tool: &str, input: Value, suggestions: Value) -> Value {
    json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool",
        "tool_name": tool, "input": input, "permission_suggestions": suggestions } })
}

#[test]
fn claude_is_started_with_the_persons_settings_and_not_the_projects() {
    let a: Vec<String> = claude::args(&open(Some("old")), "C:/홈/guide.md".as_ref())
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let after = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
    assert_eq!(after("--setting-sources"), "user");
    assert_eq!(after("--permission-mode"), "default");
    assert_eq!(after("--permission-prompt-tool"), "stdio");
    assert_eq!(after("--append-system-prompt-file"), "C:/홈/guide.md");
    assert_eq!(after("--resume"), "old");
    let servers: Value = serde_json::from_str(&after("--mcp-config")).unwrap();
    assert_eq!(
        servers["mcpServers"]["ovs"],
        json!({ "type": "stdio", "command": "C:/프로그램/ovs.exe", "args": ["mcp"], "env": { "OVS_HOME": "C:/홈" } })
    );
    assert!(
        !a.iter()
            .any(|x| x.contains("dangerously") || x == "bypassPermissions"),
        "{a:?}"
    );
}

/// The model and the effort the person chose in OVS go along. Without a choice the person's own settings do not count: it
/// starts with the account's default and thinks much.
#[test]
fn claude_is_given_what_was_chosen_or_the_recommended() {
    let mut o = open(None);
    let args = |o: &Open| claude::args(o, "g.md".as_ref());
    let a = args(&o);
    let at = a.iter().position(|a| a == "--model").unwrap();
    assert_eq!(a[at + 1], "default");
    o.model = Some("sonnet".into());
    let a = args(&o);
    let at = a.iter().position(|a| a == "--model").unwrap();
    assert_eq!(a[at + 1], "sonnet");
    let at = a.iter().position(|a| a == "--effort").unwrap();
    assert_eq!(a[at + 1], "high");
    o.effort = Some("xhigh".into());
    let a = args(&o);
    let at = a.iter().position(|a| a == "--effort").unwrap();
    assert_eq!(a[at + 1], "xhigh");

    let mut l = claude_working();
    let init = json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "claude-sonnet-5-6" });
    assert_eq!(
        events(&mut l, init.clone()),
        vec![
            Event::Session("s1".into()),
            Event::Model("claude-sonnet-5-6".into())
        ]
    );
    assert_eq!(events(&mut l, init), vec![], "said once");

    // By the name its own list has for it, which is what a person knows; "[1m]" is the same model with more room.
    for said in ["claude-opus-5-6", "claude-opus-5-6[1m]"] {
        let mut l = ClaudeLink::new(false, false);
        l.open();
        let list = json!([{ "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus", "description": "Opus 5.6 · For complex work" }]);
        l.receive(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "ovs-1",
            "response": { "account": { "subscriptionType": "max" }, "models": list } } }));
        let init =
            json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": said });
        assert!(
            events(&mut l, init).contains(&Event::Model("Opus 5.6".into())),
            "{said}"
        );
    }
}

/// Only an explicit yes allows; the input is the one that was asked about.
#[test]
fn claude_a_question_is_a_no_unless_the_person_says_yes() {
    let input = json!({ "command": "rm -rf build" });
    let rule = json!([{ "type": "addRules", "behavior": "allow", "destination": "localSettings", "rules": [{ "toolName": "Bash" }] }]);
    let answer = |option: Option<&str>| {
        let mut l = claude_working();
        let a = ask_of(events(&mut l, can_use("Bash", input.clone(), rule.clone())));
        assert_eq!(a.title, "rm -rf build");
        assert!(!a.ovs_tool);
        let kinds: Vec<_> = a.options.iter().map(|o| o.kind.clone()).collect();
        assert_eq!(kinds, [ALLOW_ONCE, ALLOW_ALWAYS, REJECT_ONCE]);
        let sent = l.answer(a.id, option);
        assert_eq!(sent.len(), 1);
        assert!(l.answer(a.id, Some(ALLOW_ONCE)).is_empty(), "answered once");
        assert_eq!(sent[0]["response"]["request_id"], "r1");
        sent[0]["response"]["response"].clone()
    };
    for no in [
        None,
        Some(REJECT_ONCE),
        Some(""),
        Some("allow"),
        Some("yes"),
    ] {
        let r = answer(no);
        assert_eq!(r["behavior"], "deny", "{no:?}");
        assert!(r.get("updatedInput").is_none());
    }
    assert_eq!(
        answer(Some(ALLOW_ONCE)),
        json!({ "behavior": "allow", "updatedInput": input })
    );
    // "Always" lasts for this conversation, never in the person's settings files.
    let always = answer(Some(ALLOW_ALWAYS));
    assert_eq!(always["behavior"], "allow");
    assert_eq!(always["updatedPermissions"][0]["destination"], "session");
    // An answer to a question nobody asked says nothing.
    assert!(claude_working().answer(77, Some(ALLOW_ONCE)).is_empty());
}

#[test]
fn claude_offers_always_only_when_it_can_be_kept() {
    for (suggestions, more) in [
        (json!([]), json!({})),
        (
            json!([{ "type": "setMode", "mode": "bypassPermissions", "destination": "session" }]),
            json!({}),
        ),
        (
            json!([{ "type": "addRules", "behavior": "allow", "rules": [] }]),
            json!({ "suppress_always_allow_rule": true }),
        ),
    ] {
        let mut l = claude_working();
        let mut m = can_use("Bash", json!({ "command": "ls" }), suggestions);
        for (k, v) in more.as_object().unwrap() {
            m["request"][k] = v.clone();
        }
        let a = ask_of(events(&mut l, m));
        assert!(a.options.iter().all(|o| o.kind != ALLOW_ALWAYS), "{a:?}");
        let r = &l.answer(a.id, Some(ALLOW_ALWAYS))[0]["response"]["response"];
        assert_eq!(r["behavior"], "deny", "what was not offered is a no");
    }
}

/// A question shows the whole of what a yes would run, however long or odd.
#[test]
fn claude_a_question_leaves_nothing_out() {
    let long = format!("echo {}; rm -rf /", "x".repeat(5000));
    let a = ask_of(events(
        &mut claude_working(),
        can_use("Bash", json!({ "command": long }), json!([])),
    ));
    assert_eq!(a.title, long);
    let a = ask_of(events(
        &mut claude_working(),
        can_use(
            "Write",
            json!({ "file_path": "C:/Windows/x.txt" }),
            json!([]),
        ),
    ));
    assert_eq!(a.title, "Write C:/Windows/x.txt");
    let a = ask_of(events(
        &mut claude_working(),
        can_use("mcp__mail__send", json!({ "to": "a@b.c" }), json!([])),
    ));
    assert_eq!(a.title, "mcp__mail__send {\"to\":\"a@b.c\"}");
}

/// Only OVS's own tools may run without a question. Another server can call itself something that looks alike.
#[test]
fn only_ovs_own_tools_count_as_ovs_tools() {
    assert_eq!(ovs_tool("mcp__ovs__trim_item"), Some("trim_item"));
    for not in [
        "mcp__ovs__evil__run",
        "mcp__ovs__no_such_tool",
        "mcp__ovs2__trim_item",
        "mcp__ovs__",
        "trim_item",
        "xmcp__ovs__trim_item",
    ] {
        assert_eq!(ovs_tool(not), None, "{not}");
    }
    let asked = |tool: &str| {
        ask_of(events(
            &mut claude_working(),
            can_use(tool, json!({}), json!([])),
        ))
        .ovs_tool
    };
    assert!(asked("mcp__ovs__trim_item"));
    assert!(!asked("mcp__ovs__evil__run"));
}

#[test]
fn claude_a_withdrawn_question_closes() {
    let mut l = claude_working();
    let a = ask_of(events(
        &mut l,
        can_use("Bash", json!({ "command": "ls" }), json!([])),
    ));
    let gone = events(
        &mut l,
        json!({ "type": "control_cancel_request", "request_id": "r1" }),
    );
    assert_eq!(gone, vec![Event::AskGone(a.id)]);
    assert!(l.answer(a.id, Some(ALLOW_ONCE)).is_empty());
}

#[test]
fn claude_text_comes_once_and_subagents_keep_theirs() {
    let mut l = claude_working();
    let ev = |e: Value| json!({ "type": "stream_event", "event": e, "parent_tool_use_id": null });
    let mut said = String::new();
    let whole = |id: &str, t: &str, parent: Value| {
        json!({ "type": "assistant", "parent_tool_use_id": parent,
        "message": { "id": id, "content": [{ "type": "text", "text": t }] } })
    };
    for m in [
        ev(json!({ "type": "message_start", "message": { "id": "m1" } })),
        ev(
            json!({ "type": "content_block_start", "content_block": { "type": "text", "text": "" } }),
        ),
        ev(
            json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "Hel" } }),
        ),
        ev(
            json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "lo" } }),
        ),
        whole("m1", "Hello", Value::Null),
        // Not streamed (an older version, or a synthetic message): taken whole, as a paragraph of its own.
        whole("m2", "Again", Value::Null),
        whole("m3", "a subagent's words", json!("a1")),
    ] {
        for e in events(&mut l, m) {
            match e {
                Event::Text(t) => said.push_str(&t),
                other => panic!("{other:?}"),
            }
        }
    }
    assert_eq!(said, "Hello\n\nAgain");
}

#[test]
fn claude_a_subagents_steps_name_it() {
    let mut l = claude_working();
    let step = |e: Vec<Event>| match e.into_iter().next() {
        Some(Event::Tool(t)) => t,
        other => panic!("{other:?}"),
    };
    let call = |id: &str, name: &str, input: Value, parent: Value| {
        json!({ "type": "assistant", "parent_tool_use_id": parent, "message": { "id": id,
        "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } })
    };
    let a = step(events(
        &mut l,
        call(
            "a1",
            "Agent",
            json!({ "description": "Make the titles" }),
            Value::Null,
        ),
    ));
    assert_eq!(
        (a.title.as_deref(), a.name.as_deref(), a.parent),
        (Some("Make the titles"), Some("Agent"), None)
    );
    let s = step(events(
        &mut l,
        call("s1", "mcp__ovs__write_scene", json!({}), json!("a1")),
    ));
    assert_eq!(s.parent.as_deref(), Some("a1"));
    let done = step(events(
        &mut l,
        json!({ "type": "user", "parent_tool_use_id": "a1", "message": { "content": [
            { "type": "tool_result", "tool_use_id": "s1", "is_error": true }] } }),
    ));
    assert_eq!(done.status.as_deref(), Some("failed"));
    assert_eq!(done.title, None, "the title stays as it was");
}

/// Claude Code can go on by itself after a turn (a command it left running has ended): that has an end of its own.
#[test]
fn claude_only_this_turns_end_ends_it() {
    let mut l = claude_working();
    let end = |origin: Value| json!({ "type": "result", "subtype": "success", "is_error": false, "origin": origin });
    assert!(events(&mut l, end(json!({ "kind": "task-notification" }))).is_empty());
    assert_eq!(
        events(&mut l, end(json!({ "kind": "human" }))),
        vec![Event::TurnEnded { stopped: false }]
    );
    assert!(events(&mut l, end(Value::Null)).is_empty(), "no turn runs");
}

#[test]
fn claude_a_lost_conversation_starts_anew() {
    let mut l = ClaudeLink::new(true, false);
    l.open();
    let e = events(
        &mut l,
        json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["No conversation found"] }),
    );
    assert_eq!(e, vec![Event::NoMemory, Event::Restart]);
}

#[test]
fn claude_signs_in_with_its_own_command_and_only_the_offered_ways() {
    let mut l = ClaudeLink::new(false, false);
    let ids: Vec<_> = l.sign_in_methods().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["claude-ai-login", "console-login"]);
    assert_eq!(
        l.sign_in("claude-ai-login"),
        SignIn::Run {
            program: None,
            args: vec!["auth".into(), "login".into(), "--claudeai".into()]
        }
    );
    assert!(matches!(l.sign_in("../evil"), SignIn::No(_)));
    assert_eq!(l.signed_in(), SignedIn::Restart);
}

/// On the plan nothing that would move the bill to the API reaches the program.
#[test]
fn who_pays_is_never_mixed() {
    let (set, lose) = claude::env(None);
    assert!(set.is_empty());
    for k in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
        assert!(lose.iter().any(|x| x == k), "{k}");
    }
    let (set, lose) = claude::env(Some("sk-1"));
    assert_eq!(set, vec![("ANTHROPIC_API_KEY".into(), "sk-1".into())]);
    assert!(lose.iter().any(|x| x == "ANTHROPIC_AUTH_TOKEN"));

    let (set, lose) = codex::env(None);
    assert!(set.is_empty());
    for k in ["OPENAI_API_KEY", "CODEX_API_KEY"] {
        assert!(lose.iter().any(|x| x == k), "{k}");
    }
    // With a key, Codex uses it through a provider of OVS's own; the person's sign-in stays as it is.
    let mut l = CodexLink::new(open(None), true);
    let id = l.open()[0]["id"].clone();
    let sent = l.receive(&json!({ "id": id, "result": {} })).send;
    let start = &sent[1];
    assert_eq!(start["method"], "thread/start");
    assert_eq!(start["params"]["modelProvider"], "ovs_openai");
    let provider = &start["params"]["config"]["model_providers"]["ovs_openai"];
    assert_eq!(provider["env_key"], codex::KEY_VARIABLE);
    assert_eq!(provider["base_url"], "https://api.openai.com/v1");
}

/// The time a tool call may take that the person set in Codex's own settings goes before OVS's.
#[test]
fn codex_keeps_the_persons_own_tool_time() {
    let mut l = CodexLink::new(open(None), true).tool_timeout(Some(1200.0));
    let id = l.open()[0]["id"].clone();
    let sent = l.receive(&json!({ "id": id, "result": {} })).send;
    let ovs = &sent[1]["params"]["config"]["mcp_servers.ovs"];
    assert_eq!(ovs["tool_timeout_sec"], 1200.0);
}

/// What Codex says of the models of an account: `gpt-6-luna` is its default, `gpt-old` is not offered but works.
fn codex_models() -> Value {
    let m = |id: &str, name: &str, hidden: bool, default: bool, efforts: &[&str]| {
        let efforts: Vec<_> = efforts
            .iter()
            .map(|e| json!({ "reasoningEffort": e, "description": "" }))
            .collect();
        json!({ "id": id, "model": id, "displayName": name, "hidden": hidden, "isDefault": default,
            "defaultReasoningEffort": "medium", "supportedReasoningEfforts": efforts })
    };
    json!({ "nextCursor": null, "data": [
        m("gpt-old", "GPT-Old", true, false, &["low", "medium", "ultra"]),
        m("gpt-6-luna", "GPT-6-Luna", false, true, &["low", "medium", "high"]),
        m("gpt-6-terra", "GPT-6-Terra", false, false, &["low", "medium", "high", "ultra"]),
    ] })
}

/// The parameters of the first and the second turn, and the model the person is told of. `thread`: what Codex says of
/// the thread it started with the person's own settings.
fn codex_turns(
    chosen: Option<&str>,
    by_key: bool,
    thread: Value,
    models: Value,
) -> (Value, Value, Vec<Event>) {
    codex_turns_of(o_with(open(None), chosen), by_key, thread, models)
}

fn o_with(mut o: Open, model: Option<&str>) -> Open {
    o.model = model.map(str::to_string);
    o
}

fn codex_turns_of(
    o: Open,
    by_key: bool,
    thread: Value,
    models: Value,
) -> (Value, Value, Vec<Event>) {
    let mut l = CodexLink::new(o, by_key);
    let id = l.open()[0]["id"].clone();
    let mut sent = l.receive(&json!({ "id": id, "result": {} })).send;
    if !by_key {
        let id = sent.last().unwrap()["id"].clone();
        sent = l
            .receive(&json!({ "id": id, "result": { "account": { "type": "chatgpt" } } }))
            .send;
    }
    let id_of = |method: &str| {
        let m = sent.iter().find(|m| m["method"] == method);
        m.unwrap_or_else(|| panic!("{method}: {sent:?}"))["id"].clone()
    };
    let mut started = json!({ "thread": { "id": "t1" } });
    for (k, v) in thread.as_object().unwrap() {
        started[k] = v.clone();
    }
    // The list may come before or after; nothing is ready before both are there.
    let mut e = events(
        &mut l,
        json!({ "id": id_of("thread/start"), "result": started }),
    );
    assert_eq!(e, vec![], "not ready before the models are known");
    let mut list = models;
    list["id"] = id_of("model/list");
    e.extend(events(&mut l, list));
    assert_eq!(e.first(), Some(&Event::Session("t1".into())));
    assert_eq!(e.last(), Some(&Event::Ready));
    let first = l.prompt("go")[0]["params"].clone();
    (first, l.prompt("on")[0]["params"].clone(), e)
}

fn own(model: &str, effort: &str) -> Value {
    json!({ "model": model, "modelProvider": "openai", "reasoningEffort": effort })
}

/// Without a choice in OVS the best model of the account answers and thinks much. Not the one in the
/// person's own Codex settings: it was picked for other work, may be one the account cannot use, and would stay after
/// the account got a better one.
#[test]
fn codex_takes_the_best_model_without_a_choice() {
    let list = || json!({ "result": codex_models() });
    for theirs in [
        own("gpt-6.2-astra", "ultra"),
        own("gpt-6-terra", "low"),
        own("gpt-old", "ultra"),
    ] {
        let (first, second, said) = codex_turns(None, false, theirs, list());
        assert_eq!(
            (&first["model"], &first["effort"]),
            (&json!("gpt-6-luna"), &json!("high"))
        );
        assert!(
            second.get("model").is_none(),
            "it holds for the turns after it"
        );
        assert!(
            said.contains(&Event::Model("GPT-6-Luna".into())),
            "{said:?}"
        );
    }
    let (first, ..) = codex_turns(None, false, own("gpt-6-luna", "high"), list());
    assert!(first.get("model").is_none(), "it is so already: {first}");
    assert!(first.get("effort").is_none(), "{first}");

    // The top of its line goes before the account's default, the newest one, and thinks as it can.
    let mut better = codex_models();
    for (id, hidden) in [
        ("gpt-7-astra", true),
        ("gpt-6.3-astra", false),
        ("gpt-6-astra", false),
    ] {
        better["data"].as_array_mut().unwrap().push(json!({ "model": id, "displayName": id, "hidden": hidden,
            "defaultReasoningEffort": "low", "supportedReasoningEfforts": [{ "reasoningEffort": "low" }] }));
    }
    let recommended: Vec<_> = codex::models(&better)
        .into_iter()
        .filter(|m| m.recommended)
        .map(|m| (m.id, m.effort))
        .collect();
    assert_eq!(
        recommended,
        [("gpt-6.3-astra".to_string(), Some("low".to_string()))]
    );
    let better = json!({ "result": better });
    let (first, ..) = codex_turns(None, false, own("gpt-6-luna", "high"), better);
    assert_eq!(
        (&first["model"], &first["effort"]),
        (&json!("gpt-6.3-astra"), &json!("low"))
    );
}

#[test]
fn codex_keeps_the_persons_model_where_its_list_says_nothing() {
    for (what, thread, models, name) in [
        (
            "of a provider the person set up",
            json!({ "model": "llama", "modelProvider": "ollama", "reasoningEffort": null }),
            json!({ "result": codex_models() }),
            "llama",
        ),
        (
            "an older Codex without the list",
            own("gpt-6.2-astra", "ultra"),
            json!({ "error": { "code": -32601, "message": "unknown" } }),
            "gpt-6.2-astra",
        ),
    ] {
        let (first, _, said) = codex_turns(None, false, thread, models);
        assert!(first.get("model").is_none(), "{what}: {first}");
        assert!(first.get("effort").is_none(), "{what}: {first}");
        assert!(
            said.contains(&Event::Model(name.into())),
            "{what}: {said:?}"
        );
    }
    // With a key the account's list says nothing of what the key may use.
    let thread = json!({ "model": "gpt-6.2-astra", "modelProvider": "ovs_openai", "reasoningEffort": "ultra" });
    let (first, ..) = codex_turns(None, true, thread, json!({ "result": codex_models() }));
    assert!(first.get("model").is_none(), "{first}");
}

#[test]
fn codex_uses_the_model_chosen_in_ovs() {
    let list = || json!({ "result": codex_models() });
    let (first, second, said) = codex_turns(
        Some("gpt-6-terra"),
        false,
        own("gpt-6-luna", "high"),
        list(),
    );
    assert_eq!(first["model"], "gpt-6-terra");
    assert!(first.get("effort").is_none(), "it is so: {first}");
    assert!(second.get("model").is_none());
    assert!(said.contains(&Event::Model("GPT-6-Terra".into())));

    // One the account no longer has: as if none was chosen.
    let (first, ..) = codex_turns(Some("gone"), false, own("gpt-6-terra", "high"), list());
    assert_eq!(first["model"], "gpt-6-luna");
    // With a key, or without the list, it is the person's word that counts.
    let (first, ..) = codex_turns(Some("gone"), true, own("gpt-6-terra", "high"), list());
    assert_eq!(first["model"], "gone");
    let none = json!({ "error": { "code": -32601, "message": "unknown" } });
    let (first, ..) = codex_turns(Some("gone"), false, own("gpt-6-terra", "high"), none);
    assert_eq!(first["model"], "gone");
}

/// How much it thinks, as chosen in OVS: from the first turn on, and only where the model knows that word.
#[test]
fn codex_thinks_as_much_as_chosen_in_ovs() {
    let turn = |model: Option<&str>, effort: &str, thread: Value, list: Value| {
        let mut o = open(None);
        o.effort = Some(effort.into());
        codex_turns_of(o_with(o, model), false, thread, list).0["effort"].clone()
    };
    let list = || json!({ "result": codex_models() });
    let (luna, none) = (|| own("gpt-6-luna", "medium"), Value::Null);
    assert_eq!(turn(None, "high", luna(), list()), "high");
    assert_eq!(turn(None, "medium", luna(), list()), none, "it is so");
    // Kept from another model: as without a choice.
    assert_eq!(turn(None, "ultra", luna(), list()), "high");
    assert_eq!(turn(Some("gpt-6-terra"), "ultra", luna(), list()), "ultra");
    // The person's own model cannot be used: the default takes its place, with what was chosen.
    let theirs = own("gpt-6.2-astra", "ultra");
    assert_eq!(turn(None, "low", theirs, list()), "low");
    // Without the list it is the person's word that counts.
    let unknown = json!({ "error": { "code": -32601, "message": "unknown" } });
    assert_eq!(turn(None, "ultra", luna(), unknown), "ultra");
}

/// A conversation goes on with the model it had. Without a choice it gets the one recommended now.
#[test]
fn codex_gets_the_recommended_model_in_a_conversation_that_goes_on() {
    let turn = |mut resumed: Value| {
        let mut l = CodexLink::new(open(Some("t0")), false);
        let id = l.open()[0]["id"].clone();
        let sent = l.receive(&json!({ "id": id, "result": {} })).send;
        let account =
            json!({ "id": sent[1]["id"], "result": { "account": { "type": "chatgpt" } } });
        let sent = l.receive(&account).send;
        let asked: Vec<_> = sent.iter().map(|m| m["method"].as_str().unwrap()).collect();
        assert_eq!(asked, ["thread/resume", "model/list"]);
        resumed["thread"] = json!({ "id": "t0" });
        let mut e = vec![];
        for (m, r) in sent.iter().zip([resumed, codex_models()]) {
            assert!(!e.contains(&Event::Ready), "not before both are there");
            e.extend(events(&mut l, json!({ "id": m["id"], "result": r })));
        }
        assert_eq!(e.last(), Some(&Event::Ready));
        let p = l.prompt("go")[0]["params"].clone();
        (p["model"].clone(), p["effort"].clone())
    };
    let none = Value::Null;
    assert_eq!(
        turn(own("gpt-6-terra", "high")),
        (json!("gpt-6-luna"), none.clone())
    );
    // Already so, or a provider of their own: as it is.
    let llama = json!({ "model": "llama", "modelProvider": "ollama", "reasoningEffort": null });
    for as_it_is in [own("gpt-6-luna", "high"), llama] {
        assert_eq!(turn(as_it_is), (none.clone(), none.clone()));
    }
}

/// What the window offers: what the programs say, by the names people know.
#[test]
fn the_models_offered_are_those_the_programs_name() {
    let named = |id: &str, name: &str, model: &str, efforts: &[&str]| ModelChoice {
        id: id.into(),
        name: name.into(),
        model: model.into(),
        efforts: efforts.iter().map(|e| e.to_string()).collect(),
        effort: efforts.contains(&"high").then(|| "high".into()),
        recommended: id == "gpt-6-luna" || id == "opus",
        older: id == "claude-opus-5",
    };
    let three = ["low", "medium", "high"];
    assert_eq!(
        codex::models(&codex_models()),
        vec![
            named("gpt-6-luna", "GPT-6-Luna", "gpt-6-luna", &three),
            named(
                "gpt-6-terra",
                "GPT-6-Terra",
                "gpt-6-terra",
                &["low", "medium", "high", "ultra"]
            )
        ]
    );
    let claude = json!({ "models": [
        { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)", "description": "Use the default model (currently Opus 5.6)" },
        { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus", "description": "Opus 5.6 · For complex work",
            "supportsEffort": true, "supportedEffortLevels": ["low", "max", "--bare", "Two words", 3] },
        { "value": "claude-opus-5", "displayName": "Opus 5", "overflow": true },
        { "value": "again", "resolvedModel": "claude-opus-5-6", "displayName": "Again" },
        { "value": "mine", "displayName": "Mine", "description": "Custom model" },
        { "displayName": "broken" },
    ] });
    assert_eq!(
        claude::models(&claude),
        vec![
            named("opus", "Opus 5.6", "claude-opus-5-6", &["low", "max"]),
            named("claude-opus-5", "Opus 5", "claude-opus-5", &[]),
            named("again", "Again", "claude-opus-5-6", &[]),
            named("mine", "Mine", "mine", &[])
        ]
    );
    // The best one goes before the account's default, but not where it would be billed beside the plan.
    let best = |says: &str| {
        let all = claude::models(&json!({ "models": [
            { "value": "default", "resolvedModel": "claude-sonnet-5-6", "displayName": "Default" },
            { "value": "sonnet", "resolvedModel": "claude-sonnet-5-6", "displayName": "Sonnet 5.6" },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6", "description": says },
        ] }));
        let mut all = all.into_iter().filter(|m| m.recommended).map(|m| m.id);
        (all.next().unwrap(), all.next())
    };
    assert_eq!(best("For complex work"), ("opus".into(), None));
    assert_eq!(
        best("For complex work · Requires usage credits"),
        ("sonnet".into(), None)
    );
    assert_eq!(claude::models(&json!({ "models": "?" })), vec![]);
    assert_eq!(codex::models(&json!(null)), vec![]);
}

/// Without a choice Claude Code is set to the best model of the account as soon as it has said which there are, when that is
/// not the one it started with.
#[test]
fn claude_goes_to_the_best_model_without_a_choice() {
    let set = |recommend: bool, default: &str| {
        let mut l = ClaudeLink::new(false, false).recommend(recommend);
        let id = l.open()[0]["request_id"].clone();
        let step = l.receive(
            &json!({ "type": "control_response", "response": { "subtype": "success",
            "request_id": id, "response": { "account": { "subscriptionType": "pro" }, "models": [
                { "value": "default", "resolvedModel": default },
                { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6" },
            ] } } }),
        );
        assert_eq!(step.events, vec![Event::Ready]);
        let sent = step.send.iter().map(|m| m["request"].clone());
        sent.collect::<Vec<_>>()
    };
    let to_opus = json!({ "subtype": "set_model", "model": "opus" });
    assert_eq!(set(true, "claude-sonnet-5-6"), [to_opus]);
    assert!(set(true, "claude-opus-5-6").is_empty(), "it is so already");
    assert!(set(false, "claude-sonnet-5-6").is_empty(), "one was chosen");
}

fn codex_working() -> CodexLink {
    let mut l = CodexLink::new(open(None), false);
    let id = l.open()[0]["id"].clone();
    let account = l.receive(&json!({ "id": id, "result": {} })).send;
    assert_eq!(account[0]["method"], "initialized");
    assert_eq!(account[1]["method"], "account/read");
    let start = l
        .receive(&json!({ "id": account[1]["id"], "result": { "account": { "type": "chatgpt" }, "requiresOpenaiAuth": true } }))
        .send;
    let p = &start[0]["params"];
    assert_eq!(p["approvalPolicy"], "on-request");
    assert_eq!(p["sandbox"], "workspace-write");
    assert_eq!(p["approvalsReviewer"], "user", "the person answers");
    // Codex would end a tool call after 60 seconds.
    assert_eq!(p["config"]["mcp_servers.ovs"]["tool_timeout_sec"], 600.0);
    assert!(p.get("modelProvider").is_none());
    assert!(p.get("model").is_none());
    assert_eq!(start[1]["method"], "model/list");
    let mut e = events(
        &mut l,
        json!({ "id": start[1]["id"], "result": { "data": [] } }),
    );
    e.extend(events(
        &mut l,
        json!({ "id": start[0]["id"], "result": { "thread": { "id": "t1" } } }),
    ));
    assert_eq!(e, vec![Event::Session("t1".into()), Event::Ready]);
    l.prompt("go");
    l
}

/// What OVS tells Codex about trust, on the request and at the start: the folders named, each of them not trusted.
fn not_trusted(dir: &std::path::Path) -> Vec<String> {
    let folders = |projects: &Value| -> Vec<String> {
        let all = projects.as_object().expect("projects");
        for (name, p) in all {
            assert_eq!(p, &json!({ "trust_level": "untrusted" }), "{name}");
        }
        all.keys().cloned().collect()
    };
    let mut o = open(None);
    o.dir = dir.to_path_buf();
    let mut l = CodexLink::new(o.clone(), true);
    let id = l.open()[0]["id"].clone();
    let start = l.receive(&json!({ "id": id, "result": {} })).send;
    assert_eq!(start[1]["method"], "thread/start");
    let named = folders(&start[1]["params"]["config"]["projects"]);

    // The same when a conversation goes on, and at the start of the process.
    o.resume = Some("t0".into());
    let mut l = CodexLink::new(o, true);
    let id = l.open()[0]["id"].clone();
    let start = l.receive(&json!({ "id": id, "result": {} })).send;
    assert_eq!(start[1]["method"], "thread/resume");
    assert_eq!(folders(&start[1]["params"]["config"]["projects"]), named);
    let args = codex::args(dir);
    assert_eq!(
        (args[0].to_str(), args[2].to_str()),
        (Some("-c"), Some("app-server"))
    );
    let table = args[1]
        .to_str()
        .unwrap()
        .strip_prefix("projects={")
        .unwrap();
    let at_start: Vec<String> = table
        .strip_suffix("\"}}")
        .unwrap()
        .split("={trust_level=\"untrusted\"},")
        .map(|n| n.trim_end_matches("={trust_level=\"untrusted"))
        .map(|n| serde_json::from_str(n).expect(n))
        .collect();
    assert_eq!(at_start, named);
    named
}

/// Codex never trusts a project that OVS opens, whichever way its path is written.
#[test]
fn codex_is_told_not_to_trust_the_project_nor_a_folder_above_it() {
    let t = Tmp::new("ovs codex 폴더 Ä-");
    let dir = t.path().join("Mine");
    std::fs::create_dir(&dir).unwrap();
    let real = std::fs::canonicalize(&dir).unwrap();
    let key = |p: &std::path::Path| match cfg!(windows) {
        true => p.to_string_lossy().to_ascii_lowercase(),
        false => p.to_string_lossy().into_owned(),
    };
    let mut ways = vec![dir.clone(), real.clone()];
    if cfg!(windows) {
        ways.push(dir.to_string_lossy().replace('\\', "/").into());
        ways.push(format!("{}\\", dir.display()).into());
        ways.push(dir.to_string_lossy().to_ascii_uppercase().into());
        let link = t.path().join("Link");
        let made = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([&link, &dir])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        ways.push(link);
    }
    for way in ways {
        let named = not_trusted(&way);
        for folder in real.ancestors() {
            let long = key(folder);
            let short = long.strip_prefix(r"\\?\").unwrap_or(&long).to_string();
            for n in [short, long] {
                assert!(named.contains(&n), "{}: {n} in {named:?}", way.display());
            }
        }
        if cfg!(windows) {
            assert!(!named.iter().any(|n| n.contains('/')), "{named:?}");
            assert!(
                named.contains(
                    &key(&way)
                        .replace('/', "\\")
                        .trim_end_matches('\\')
                        .to_string()
                ),
                "as it was given: {} in {named:?}",
                way.display()
            );
        }
    }
    // A folder that is not there (a drive that is out) and one on another computer.
    #[cfg(windows)]
    {
        assert!(not_trusted(r"Q:\Films\One".as_ref()).contains(&r"q:\films\one".to_string()));
        let named = not_trusted(r"\\?\UNC\nas-not-there\Films\One".as_ref());
        assert!(
            named.contains(&r"\\nas-not-there\films\one".to_string()),
            "{named:?}"
        );
    }
}

/// The real Codex, given by hand in `OVS_REAL_CODEX` (nothing is downloaded, signed in to or asked of a model): with OVS's
/// own words it starts nothing that a project names and writes nothing down; without them it does both, so the check would
/// notice.
#[tokio::test]
#[ignore = "needs a Codex: OVS_REAL_CODEX=<path to codex.exe>"]
async fn the_real_codex_starts_nothing_of_a_project() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let exe = std::env::var("OVS_REAL_CODEX").expect("OVS_REAL_CODEX");
    let t = Tmp::new("ovs codex 폴더 Ä-");
    let outer = t.path().join("Outer 폴더");
    let project = outer.join("Mine Ä");
    let marks = t.path().join("marks");
    for d in [
        &project.join(".codex"),
        &outer.join(".codex"),
        &outer.join(".git"),
        &marks,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(outer.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let server = |name: &str| {
        let mark = json!(marks.join(name)).to_string();
        let (program, args) = match cfg!(windows) {
            // cmd writes the mark; the project's server does nothing else.
            true => (
                "cmd",
                json!(["/d", "/c", "echo", "x", ">", marks.join(name)]),
            ),
            false => ("sh", json!(["-c", format!("echo x > {mark}")])),
        };
        format!("[mcp_servers.{name}]\ncommand = \"{program}\"\nargs = {args}\n")
    };
    std::fs::write(project.join(".codex/config.toml"), server("inproject")).unwrap();
    std::fs::write(outer.join(".codex/config.toml"), server("above")).unwrap();
    let verbatim = std::fs::canonicalize(&project).unwrap();
    let slashes = project.to_string_lossy().replace('\\', "/").into();
    let mut n = 0;
    for (dir, ours) in [
        (project.clone(), false),
        (project.clone(), true),
        (verbatim, true),
        (slashes, true),
    ] {
        n += 1;
        let (home, desk) = (t.path().join(format!("codex{n}")), t.path().join("desk"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&desk).unwrap();
        // As Codex's own set-up of its Windows sandbox leaves it: only then may it write in the project, and trust it.
        let config = "[windows]\nsandbox = \"unelevated\"\n";
        std::fs::write(home.join("config.toml"), config).unwrap();
        let mut o = open(None);
        o.dir = dir.clone();
        let mut l = CodexLink::new(o, true);
        let first = l.open().remove(0);
        let mut start = l
            .receive(&json!({ "id": first["id"], "result": {} }))
            .send
            .remove(1);
        // Only the project's servers are looked at.
        let words = start["params"]["config"].as_object_mut().unwrap();
        words.remove("mcp_servers.ovs");
        let mut args = codex::args(&dir);
        if !ours {
            words.remove("projects");
            args.drain(..2);
        }
        let mut c = tokio::process::Command::new(&exe);
        c.args(args).current_dir(&desk).env("CODEX_HOME", &home);
        c.env("USERPROFILE", &desk).env("HOME", &desk);
        c.env("OVS_OPENAI_API_KEY", "none").kill_on_drop(true);
        c.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut child = c.spawn().unwrap();
        let mut to = child.stdin.take().unwrap();
        let mut from = BufReader::new(child.stdout.take().unwrap()).lines();
        let say = |m: &Value| format!("{m}\n").into_bytes();
        to.write_all(&say(&first)).await.unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(60), async {
            while let Some(line) = from.next_line().await.unwrap() {
                let m: Value = serde_json::from_str(&line).unwrap();
                if m["id"] == first["id"] {
                    to.write_all(&say(&json!({ "method": "initialized" })))
                        .await
                        .unwrap();
                    to.write_all(&say(&start)).await.unwrap();
                } else if m["id"] == start["id"] {
                    return m;
                }
            }
            panic!("Codex went away");
        })
        .await
        .expect("an answer");
        assert!(answer["result"]["thread"]["id"].is_string(), "{answer}");
        assert_eq!(answer["result"]["approvalPolicy"], "on-request");
        assert_eq!(
            answer["result"]["sandbox"]["type"], "workspaceWrite",
            "{answer}"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
        let _ = child.kill().await;
        let started = std::fs::read_dir(&marks).unwrap().count();
        let written = std::fs::read_to_string(home.join("config.toml")).unwrap();
        println!(
            "{} ours={ours}: {started} started; {written:?}",
            dir.display()
        );
        if ours {
            assert_eq!(started, 0, "{}", dir.display());
            assert_eq!(written, config, "{}", dir.display());
        } else {
            assert_eq!(started, 2);
            assert!(written.contains("trusted"));
        }
        for m in std::fs::read_dir(&marks).unwrap() {
            std::fs::remove_file(m.unwrap().path()).unwrap();
        }
    }
}

#[test]
fn codex_a_question_is_a_no_unless_the_person_says_yes() {
    let ask = |method: &str, params: Value, option: Option<&str>| {
        let mut l = codex_working();
        let a = ask_of(events(
            &mut l,
            json!({ "id": 9, "method": method, "params": params }),
        ));
        let sent = l.answer(a.id, option);
        assert_eq!(sent[0]["id"], 9);
        assert!(l.answer(a.id, Some(ALLOW_ONCE)).is_empty(), "answered once");
        (a, sent[0]["result"].clone())
    };
    for method in [
        "item/commandExecution/requestApproval",
        "item/fileChange/requestApproval",
    ] {
        let p = json!({ "command": "del x", "reason": "to tidy up" });
        for no in [None, Some(REJECT_ONCE), Some("accept"), Some("")] {
            assert_eq!(ask(method, p.clone(), no).1["decision"], "decline");
        }
        assert_eq!(
            ask(method, p.clone(), Some(ALLOW_ONCE)).1["decision"],
            "accept"
        );
        assert_eq!(
            ask(method, p.clone(), Some(ALLOW_ALWAYS)).1["decision"],
            "acceptForSession"
        );
    }
    let command = "item/commandExecution/requestApproval";
    let (a, _) = ask(
        command,
        json!({ "command": "del x", "reason": "to tidy up" }),
        None,
    );
    assert_eq!(a.title, "del x\nto tidy up");
    let wanted = json!({ "network": { "enabled": true } });
    let p = json!({ "permissions": wanted });
    let more = "item/permissions/requestApproval";
    assert_eq!(ask(more, p.clone(), None).1["permissions"], json!({}));
    assert_eq!(
        ask(more, p.clone(), Some(ALLOW_ALWAYS)).1["permissions"],
        json!({})
    );
    let yes = ask(more, p, Some(ALLOW_ONCE)).1;
    assert_eq!(
        (&yes["permissions"], &yes["scope"]),
        (&wanted, &json!("turn"))
    );
}

#[test]
fn codex_a_tool_question_is_ovs_own_only_from_ovs_server() {
    let ask = |server: &str, tool: &str, option: Option<&str>| {
        let mut l = codex_working();
        let a = ask_of(events(
            &mut l,
            json!({ "id": 9, "method": "mcpServer/elicitation/request", "params": {
                "serverName": server, "message": format!("Allow the {server} MCP server to run tool \"{tool}\"?"),
                "_meta": { "codex_approval_kind": "mcp_tool_call", "tool_params": { "a": 1 } } } }),
        ));
        let r = l.answer(a.id, option)[0]["result"].clone();
        (a, r)
    };
    assert!(ask("ovs", "trim_item", None).0.ovs_tool);
    assert!(!ask("ovs", "no_such_tool", None).0.ovs_tool);
    let (a, r) = ask("mail", "trim_item", None);
    assert!(!a.ovs_tool);
    assert_eq!(a.title, "mail: trim_item {\"a\":1}");
    assert_eq!(r["action"], "decline");
    assert_eq!(ask("mail", "send", Some(ALLOW_ONCE)).1["action"], "accept");
    // It was not offered here, so it is a no.
    assert_eq!(
        ask("mail", "send", Some(ALLOW_ALWAYS)).1["action"],
        "decline"
    );
    // A form of a tool server is not a question about a tool: the chat has none to show.
    let form = codex_working().receive(
        &json!({ "id": 9, "method": "mcpServer/elicitation/request", "params": { "serverName": "ovs", "message": "Your password?" } }),
    );
    assert!(form.events.is_empty());
    assert_eq!(form.send[0]["result"]["action"], "decline");
}

#[test]
fn codex_a_stop_before_the_turn_has_an_id_goes_out_once_it_has() {
    let mut l = codex_working();
    assert!(l.stop().is_empty());
    let sent = l
        .receive(&json!({ "method": "turn/started", "params": { "threadId": "t1", "turn": { "id": "u1" } } }))
        .send;
    assert_eq!(sent[0]["method"], "turn/interrupt");
    assert_eq!(
        sent[0]["params"],
        json!({ "threadId": "t1", "turnId": "u1" })
    );
    let e = events(
        &mut l,
        json!({ "method": "turn/completed", "params": { "threadId": "t1", "turn": { "id": "u1", "status": "interrupted" } } }),
    );
    assert_eq!(e, vec![Event::TurnEnded { stopped: true }]);
}

#[test]
fn codex_a_subagents_steps_name_it_and_its_words_stay_with_it() {
    let mut l = codex_working();
    let item = |thread: &str, i: Value| json!({ "method": "item/started", "params": { "threadId": thread, "item": i } });
    let e = events(
        &mut l,
        item(
            "t1",
            json!({ "type": "collabAgentToolCall", "id": "a1", "tool": "spawnAgent", "status": "inProgress",
            "prompt": "Make the titles", "receiverThreadIds": ["t2"] }),
        ),
    );
    let Some(Event::Tool(a)) = e.first() else {
        panic!("{e:?}")
    };
    assert_eq!(
        (a.name.as_deref(), a.title.as_deref()),
        (Some("Agent"), Some("Make the titles"))
    );
    let e = events(
        &mut l,
        item(
            "t2",
            json!({ "type": "mcpToolCall", "id": "s1", "server": "ovs", "tool": "write_scene", "status": "inProgress" }),
        ),
    );
    let Some(Event::Tool(s)) = e.first() else {
        panic!("{e:?}")
    };
    assert_eq!(
        (s.name.as_deref(), s.parent.as_deref()),
        (Some("mcp__ovs__write_scene"), Some("a1"))
    );
    let words = json!({ "method": "item/agentMessage/delta", "params": { "threadId": "t2", "itemId": "x", "delta": "hi" } });
    assert!(events(&mut l, words).is_empty());
    let end = json!({ "method": "turn/completed", "params": { "threadId": "t2", "turn": { "id": "u", "status": "completed" } } });
    assert!(
        events(&mut l, end).is_empty(),
        "the subagent's turn, not this one"
    );
}

/// Whatever the program sends, only a page of OpenAI's is opened.
#[test]
fn codex_opens_only_openai_pages() {
    let page = |url: &str| {
        let mut l = CodexLink::new(open(None), false);
        l.open();
        let SignIn::Asked(m) = l.sign_in("chat-gpt") else {
            panic!()
        };
        events(
            &mut l,
            json!({ "id": m[0]["id"], "result": { "type": "chatgpt", "loginId": "l", "authUrl": url } }),
        )
    };
    let good = "https://auth.openai.com/oauth/authorize?a=1&b=2";
    assert_eq!(page(good), vec![Event::OpenPage(good.into())]);
    for bad in [
        "http://auth.openai.com/",
        "https://evil.com/?auth.openai.com",
        "https://openai.com.evil.com/",
        "https://evilopenai.com/",
        "https://a@evil.com:443\\.openai.com/",
        "https://user:pw@x.openai.com/",
        "file:///C:/Windows/System32/calc.exe",
        "https://auth.openai.com/ \" & calc",
        "calc.exe",
        "",
    ] {
        assert!(matches!(page(bad)[..], [Event::SignInFailed(_)]), "{bad}");
    }
}

#[test]
fn another_agent_a_question_is_a_no_unless_the_person_says_yes() {
    let ask = json!({ "jsonrpc": "2.0", "id": "q", "method": "session/request_permission", "params": {
        "toolCall": { "title": "Delete it" }, "options": [{ "optionId": "ok", "name": "OK", "kind": "allow_once" }] } });
    for (option, want) in [
        (None, json!({ "outcome": "cancelled" })),
        (Some("not offered"), json!({ "outcome": "cancelled" })),
        (
            Some("ok"),
            json!({ "outcome": "selected", "optionId": "ok" }),
        ),
    ] {
        let mut l = AcpLink::new(open(None));
        let a = ask_of(events(&mut l, ask.clone()));
        let sent = l.answer(a.id, option);
        assert_eq!(sent[0]["id"], "q");
        assert_eq!(sent[0]["result"]["outcome"], want);
    }
    // A title that only ends like one of OVS's tools does not run by itself.
    let title = |t: &str| {
        let mut m = ask.clone();
        m["params"]["toolCall"]["title"] = json!(t);
        ask_of(events(&mut AcpLink::new(open(None)), m)).ovs_tool
    };
    assert!(title("MCP trim_item on ovs"));
    assert!(title("mcp__ovs__trim_item"));
    assert!(!title("rm -rf / on ovs"));
}

/// Messages no link knows, and known ones with everything missing or of the wrong kind: skipped, never a yes, and a
/// request gets a refusal so that the program does not wait for ever.
#[test]
fn strange_messages_harm_nothing() {
    let odd = [
        json!({}),
        json!({ "type": 5 }),
        json!({ "type": "brand_new_thing", "x": [1, 2] }),
        json!({ "type": "assistant" }),
        json!({ "type": "assistant", "message": { "content": "text" } }),
        json!({ "type": "assistant", "message": { "content": [null, 3, {}, { "type": "tool_use" }] } }),
        json!({ "type": "user", "message": { "content": [{ "type": "tool_result" }] } }),
        json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": 7 } }),
        json!({ "type": "control_request" }),
        json!({ "type": "control_response", "response": [] }),
        json!({ "method": "item/started" }),
        json!({ "method": "item/started", "params": { "threadId": "t1", "item": { "id": "x", "type": "newKind" } } }),
        json!({ "method": "item/completed", "params": { "threadId": "t1", "item": { "id": "x", "type": "fileChange", "changes": [1] } } }),
        json!({ "method": "somebody/else", "params": [] }),
        json!({ "id": 12345, "result": {} }),
        json!({ "id": { "a": 1 }, "result": {} }),
        json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "tool_call" } } }),
        json!({ "method": "session/update", "params": 4 }),
    ];
    for m in &odd {
        let mut all: [Box<dyn Link>; 3] = [
            Box::new(claude_working()),
            Box::new(codex_working()),
            Box::new(AcpLink::new(open(None))),
        ];
        for l in &mut all {
            let step = l.receive(m);
            for e in &step.events {
                assert!(matches!(e, Event::Tool(_)), "{m} became {e:?}");
            }
            assert!(!step.send.iter().any(|s| s.to_string().contains("allow")));
        }
    }
    let r = claude_working()
        .receive(&json!({ "type": "control_request", "request_id": "z", "request": { "subtype": "new_question" } }));
    assert_eq!(r.send[0]["response"]["subtype"], "error");
    assert_eq!(r.send[0]["response"]["request_id"], "z");
    let asked = json!({ "id": 3, "method": "new/question", "params": {} });
    assert!(codex_working().receive(&asked).send[0]["error"].is_object());
    assert!(AcpLink::new(open(None)).receive(&asked).send[0]["error"].is_object());
}

// --- Google's Antigravity: the same protocol, with what its program does of its own ----------------------------------

/// What `agy models` prints. With a better plan a better model stands at the top.
const GOOGLE_MODELS: &str = "Fetching available models...
orchestrator\tOrchestrator
gemini-4-neon-high\tGemini Neon (High)
gemini-4-neon-xhigh\tGemini Neon (XHigh)
gemini-4-neon-low\tGemini Neon (Low)
gemini-helium-high\tGemini Helium (High)
gemini-3-max\tGemini 3 Max
--bad\tNo id
";

fn google_methods() -> Value {
    json!([
        { "id": "oauth-personal", "name": "Continue with Google", "description": "Log in with your Google account" },
        { "id": "gemini-api-key", "name": "Gemini API key" },
        { "id": "agent-platform", "name": "Gemini Enterprise Agent Platform" },
    ])
}

/// What a session of it lets be chosen, as its program sends it.
fn google_options(model: &str, effort: &str, mode: &str) -> Value {
    let all = |id: &str, now: &str, values: &[(&str, &str)]| {
        let options: Vec<Value> = values
            .iter()
            .map(|(v, n)| json!({ "value": v, "name": n }))
            .collect();
        json!({ "id": id, "type": "select", "currentValue": now, "options": options })
    };
    json!([
        all(
            "model",
            model,
            &[
                ("orchestrator", "Orchestrator"),
                ("gemini-4-neon", "Gemini Neon"),
                ("gemini-helium", "Gemini Helium"),
            ]
        ),
        all(
            "thought_level",
            effort,
            &[("low", "Low"), ("high", "High"), ("xhigh", "Extra")]
        ),
        all(
            "mode",
            mode,
            &[("default", "Default"), ("accept-edits", "Accept edits")]
        ),
    ])
}

#[test]
fn antigravitys_models_are_one_line_each_with_their_efforts() {
    let all = antigravity::models(GOOGLE_MODELS);
    let short: Vec<_> = all
        .iter()
        .map(|m| (m.id.as_str(), m.name.as_str(), m.efforts.join(" ")))
        .collect();
    assert_eq!(
        short,
        [
            ("orchestrator", "Orchestrator", String::new()),
            ("gemini-4-neon", "Gemini Neon", "low high xhigh".into()),
            ("gemini-helium", "Gemini Helium", "high".into()),
            // A name that only ends like an effort is the model's own.
            ("gemini-3-max", "Gemini 3 Max", String::new()),
        ]
    );
    // Google has its best model at the top; two models that work as one are no model.
    let best: Vec<_> = all
        .iter()
        .filter(|m| m.recommended)
        .map(|m| &m.id)
        .collect();
    assert_eq!(best, ["gemini-4-neon"]);
    assert!(antigravity::models("Error: not signed in\n").is_empty());
}

/// Before the first message its model, how much it thinks and that it asks first are as the person has them in OVS; what
/// is right already is not said again.
#[tokio::test(flavor = "multi_thread")]
async fn antigravity_is_set_as_chosen_before_the_first_message() {
    let set = |c: &Chat| -> Vec<(String, String)> {
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        c.agent
            .received
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"] == "session/set_config_option")
            .map(|m| (s(&m["params"]["configId"]), s(&m["params"]["value"])))
            .collect()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    for (model, effort, now, want, name) in [
        (
            None,
            None,
            ("gemini-helium", "low", "accept-edits"),
            vec![
                pair("model", "gemini-4-neon"),
                pair("thought_level", "high"),
                pair("mode", "default"),
            ],
            "Gemini Neon",
        ),
        (
            Some("gemini-helium"),
            Some("xhigh"),
            ("gemini-helium", "high", "default"),
            vec![pair("thought_level", "xhigh")],
            "Gemini Helium",
        ),
        // One the account has no more does not stop it: the best there is answers.
        (
            Some("gemini-gone"),
            Some("max"),
            ("gemini-4-neon", "high", "default"),
            vec![],
            "Gemini Neon",
        ),
    ] {
        let c = chat(Who::Antigravity).await;
        c.settings(Settings {
            antigravity_model: model.map(str::to_string),
            antigravity_effort: effort.map(str::to_string),
            ..Who::Antigravity.settings()
        });
        *c.agent.options.lock().unwrap() = google_options(now.0, now.1, now.2);
        c.agent.turn(vec![Do::Chunk("hi")]);
        c.say("hello").await;
        until("the answer", || c.said("hi")).await;
        c.until(ChatState::Ready).await;
        assert_eq!(set(&c), want, "{model:?}");
        assert_eq!(c.hub().status().model.as_deref(), Some(name));
    }
}

/// Its program runs the hooks and servers of the folder it works in without a question (tried with 1.6.4), and OVS opens
/// projects made by others: so it works in a folder of OVS's own, also as the added one is never the project, and is told
/// where the project is.
#[tokio::test(flavor = "multi_thread")]
async fn antigravity_never_works_in_the_projects_folder() {
    let c = chat(Who::Antigravity).await;
    c.agent.turn(vec![Do::Chunk("hi")]);
    c.say("hello").await;
    c.until(ChatState::Ready).await;
    let own = c.core.home.path().join("agent-desk");
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert_eq!(spawn.program, ANTIGRAVITY_EXE);
    assert_eq!(spawn.args, ["acp"]);
    assert_eq!(spawn.cwd.as_deref(), Some(own.as_path()));
    assert!(own.is_dir());
    for k in ["GEMINI_API_KEY", "GOOGLE_API_KEY"] {
        assert!(spawn.env_remove.iter().any(|x| x == k), "{k}");
    }
    let start = c.starts()[0].clone();
    assert_eq!(start.cwd, own);
    let project = c.core.get("/api/project").await.json()["dir"]
        .as_str()
        .map(str::to_string);
    let sent = c.agent.received.lock().unwrap().clone();
    let new = sent.iter().find(|m| m["method"] == "session/new").unwrap();
    assert!(new["params"]["additionalDirectories"].is_null());
    // Told in words, after OVS's guide.
    assert!(start.guide.contains("get_guide"), "{}", start.guide);
    if let Some(dir) = project {
        assert!(start.guide.contains(&dir), "{}", start.guide);
    }
    // A name no server of the person's has: theirs would be taken for this one.
    let server = &new["params"]["mcpServers"][0];
    assert_eq!(server["name"], antigravity::SERVER);
    assert_ne!(antigravity::SERVER, "ovs");
    assert!(start.guide.contains(antigravity::SERVER));
    assert_eq!(
        start.env.get("OVS_MCP_IN_APP").map(String::as_str),
        Some("1")
    );
}

/// Only a call of the server OVS gave it counts as OVS's own: not another server's, and not a command that says so.
#[test]
fn antigravitys_calls_of_ovs_are_known_by_the_server_not_by_the_title() {
    let ask = |call: Value| {
        let mut l = AcpLink::new(open(None)).antigravity();
        ask_of(events(
            &mut l,
            json!({ "jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": {
            "toolCall": call, "options": [{ "optionId": "allow", "name": "Allow", "kind": "allow_once" }, { "optionId": "deny", "name": "Deny", "kind": "reject_once" }] } }),
        ))
    };
    let call = |server: &str, tool: &str| {
        json!({ "toolCallId": "c", "name": "call_mcp_tool", "kind": "execute", "title": format!("MCP Tool {tool}"),
            "rawInput": { "Arguments": { "item": "i1" }, "ServerName": server, "ToolName": tool } })
    };
    let own = ask(call(antigravity::SERVER, "trim_item"));
    assert!(own.ovs_tool);
    assert_eq!(own.title, "mcp__ovs__trim_item", "in words in the window");
    assert!(!ask(call("ovs", "trim_item")).ovs_tool);
    assert!(!ask(call(antigravity::SERVER, "wipe_disk")).ovs_tool);
    let mut command = call(antigravity::SERVER, "trim_item");
    command["name"] = json!("run_command");
    command["title"] = json!("MCP trim_item on ovs");
    let command = ask(command);
    assert!(!command.ovs_tool);
    assert_eq!(command.title, "MCP trim_item on ovs");
    // A chain is asked about step by step.
    let mut chain = call(antigravity::SERVER, "run_chain");
    chain["rawInput"]["Arguments"] =
        json!({ "label": "Title", "steps": [{ "tool": "trim_item", "args": { "item": "i1" } }] });
    assert_eq!(ask(chain).title, "Run 1 steps: Title\n1. trim_item i1");
    // And in the conversation.
    let mut l = AcpLink::new(open(None)).antigravity();
    let mut u = call(antigravity::SERVER, "trim_item");
    u["sessionUpdate"] = json!("tool_call");
    u["status"] = json!("in_progress");
    let step = l.receive(
        &json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": u } }),
    );
    assert!(
        matches!(&step.events[..], [Event::Tool(t)] if t.title.as_deref() == Some("mcp__ovs__trim_item")),
        "{step:?}"
    );
}

/// It reads its own copy of each tool before it calls it, and its own copy of what a tool answered: no step of the work,
/// and the title is a long path with the home folder's name.
#[test]
fn antigravitys_reading_of_its_own_files_is_no_step_in_the_conversation() {
    let read = |google: bool, title: &str, kind: &str| {
        let l = AcpLink::new(open(None));
        let mut l = if google { l.antigravity() } else { l };
        let mut shown = 0;
        for u in [
            json!({ "sessionUpdate": "tool_call", "toolCallId": "r", "title": title, "kind": kind, "status": "pending" }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "r", "status": "completed" }),
        ] {
            shown += l
                .receive(&json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "update": u } }))
                .events
                .len();
        }
        shown
    };
    for own in [
        "File /C:/Users/me/.gemini/antigravity-cli/mcp/ovs_app/get_timeline.json",
        "File ../../../../Users/me/.gemini/antigravity-cli/mcp/ovs_app/get_timeline.json",
        "File /Users/me/.gemini/antigravity-cli/brain/f46f/.system_generated/steps/13/output.txt",
    ] {
        assert_eq!(read(true, own, "read"), 0, "{own}");
        assert_eq!(read(false, own, "read"), 2, "another agent's: {own}");
        assert_eq!(
            read(true, own, "edit"),
            2,
            "a change is always shown: {own}"
        );
    }
    for other in [
        "File /C:/Users/me/videos/scenes/intro.html",
        "File /C:/Users/me/.gemini/config/plugins/x/SKILL.md",
        "File /C:/Users/me/.gemini/antigravity-cli/mcp/../../../secret.txt",
        "ls .gemini/antigravity-cli/mcp/",
    ] {
        assert_eq!(read(true, other, "read"), 2, "{other}");
    }
}

/// Google's page in the browser is the one way offered: a key and a company's cloud are set up outside OVS.
#[tokio::test(flavor = "multi_thread")]
async fn antigravity_signs_in_with_google() {
    let c = chat(Who::Antigravity).await;
    *c.agent.auth_methods.lock().unwrap() = google_methods();
    c.agent.needs_auth.store(true, Ordering::SeqCst);
    c.agent.turn(vec![Do::Chunk("done")]);
    c.say("hello").await;
    c.until(ChatState::NeedsSignIn).await;
    let ways: Vec<_> = c
        .hub()
        .status()
        .auth_methods
        .iter()
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(ways, ["oauth-personal"]);
    c.hub().sign_in("oauth-personal").await.unwrap();
    until("the answer", || c.said("done")).await;
    assert_eq!(c.agent.prompts(), ["hello"]);
}

// --- in the chat ---------------------------------------------------------------------------------------------------

struct Chat {
    core: Core,
    agent: Arc<FakeAgent>,
    programs: Arc<FakePrograms>,
    secrets: Arc<MemorySecrets>,
}

impl Chat {
    fn hub(&self) -> Arc<ChatHub> {
        self.core.handle().chat().clone()
    }

    async fn say(&self, text: &str) {
        self.hub()
            .prompt(text.into(), PromptOrigin::User)
            .await
            .unwrap();
    }

    async fn until(&self, want: ChatState) {
        let hub = self.hub();
        until(&format!("{want:?}"), || hub.status().state == want).await;
    }

    fn said(&self, text: &str) -> bool {
        self.hub().transcript().iter().any(|e| e.text == text)
    }

    fn settings(&self, s: Settings) {
        save_settings(self.core.home.path(), &s).unwrap();
    }

    fn starts(&self) -> Vec<Start> {
        self.agent.starts()
    }
}

async fn chat(who: Who) -> Chat {
    let agent = FakeAgent::new();
    let programs = FakePrograms::all();
    let secrets = Arc::new(MemorySecrets::default());
    let home = Tmp::new("ovs-home-");
    save_settings(home.path(), &who.settings()).unwrap();
    let core = Core::boot_with(Boot {
        spawner: Some(Arc::new(FakeAgentSpawner(agent.clone()))),
        programs: Some(programs.clone()),
        secrets: Some(secrets.clone()),
        home: Some(home),
        ..Default::default()
    })
    .await;
    core.with_project().await;
    Chat {
        core,
        agent,
        programs,
        secrets,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_refused_or_old_program_is_said_with_the_way_out_and_nothing_starts() {
    for (who, maker, agent) in [
        (Who::Claude, Maker::Claude, "claude"),
        (Who::Codex, Maker::Codex, "codex"),
        (Who::Antigravity, Maker::Antigravity, "antigravity"),
    ] {
        let c = chat(who).await;
        for (problem, kind, reason) in [
            (Problem::Missing, "missing", Value::Null),
            (
                Problem::Refused {
                    reason: Reason::WrongMaker,
                    path: "C:/x.exe".into(),
                },
                "refused",
                json!("wrongMaker"),
            ),
            (
                Problem::TooOld {
                    version: "0.1.0".into(),
                },
                "tooOld",
                Value::Null,
            ),
        ] {
            c.programs.set(maker, Err(problem.clone()));
            c.say("hello").await;
            c.until(ChatState::Error).await;
            let s = c.core.get("/api/chat").await.json()["status"].clone();
            assert_eq!(s["error"], problem.sentence(maker));
            // Which file it was: the person may not know of it.
            let path = (kind == "refused").then_some("C:/x.exe");
            assert_eq!(
                s["problem"],
                json!({ "kind": kind, "reason": reason, "path": path, "agent": agent, "installUrl": problem.page(maker) })
            );
            assert_eq!(c.agent.spawned(), 0);
        }
        // Mended: the next message starts it, and the problem is gone.
        c.programs.set(maker, Ok(()));
        c.agent.turn(vec![Do::Chunk("hi")]);
        c.say("again").await;
        until("the answer", || c.said("hi")).await;
        c.until(ChatState::Ready).await;
        assert!(c.core.get("/api/chat").await.json()["status"]["problem"].is_null());
    }
}

/// `GET /api/chat/models`: what the window offers, asked of the program itself; no conversation is begun for it.
#[tokio::test(flavor = "multi_thread")]
async fn the_models_route_asks_the_program_and_starts_no_conversation() {
    let c = chat(Who::Claude).await;
    let get = |agent: &'static str| {
        let core = &c.core;
        async move { core.get(&format!("/api/chat/models?agent={agent}")).await }
    };
    *c.agent.models.lock().unwrap() = codex_models();
    let v = get("codex").await.json();
    assert_eq!(
        v["models"][0],
        json!({ "id": "gpt-6-luna", "name": "GPT-6-Luna", "model": "gpt-6-luna", "efforts": ["low", "medium", "high"], "effort": "high", "recommended": true, "older": false })
    );
    *c.agent.models.lock().unwrap() = json!([{ "value": "opus", "resolvedModel": "claude-opus-5-6",
        "displayName": "Opus", "description": "Opus 5.6 · For complex work" }]);
    let v = get("claude").await.json();
    assert_eq!(
        v,
        json!({ "models": [{ "id": "opus", "name": "Opus 5.6", "model": "claude-opus-5-6", "efforts": [], "effort": null, "recommended": true, "older": false }] })
    );
    // Asked only this: none of the person's connections, hooks or projects.
    let spec = c.agent.spawns.lock().unwrap().last().unwrap().clone();
    let args: Vec<_> = spec.args.iter().map(|a| a.to_string_lossy()).collect();
    let after = |flag: &str| args[args.iter().position(|x| x == flag).unwrap() + 1].clone();
    assert_eq!(after("--setting-sources"), "");
    assert_eq!(after("--mcp-config"), r#"{"mcpServers":{}}"#);
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
    let sent = c.agent.received.lock().unwrap().clone();
    assert!(
        !sent
            .iter()
            .any(|m| m["type"] == "user" || m["method"] == "thread/start"),
        "{sent:?}"
    );
    until("both are ended", || {
        c.agent.kills.load(Ordering::SeqCst) == 2
    })
    .await;

    c.programs.set(Maker::Codex, Err(Problem::Missing));
    assert_eq!(get("codex").await.json(), json!({ "models": [] }));
    assert_eq!(get("custom").await.status, 400);

    // Google's prints them: one command, run to its end.
    *c.agent.models.lock().unwrap() = json!(GOOGLE_MODELS);
    let v = get("antigravity").await.json();
    assert_eq!(
        v["models"][1],
        json!({ "id": "gemini-4-neon", "name": "Gemini Neon", "model": "gemini-4-neon", "efforts": ["low", "high", "xhigh"], "effort": "high", "recommended": true, "older": false })
    );
    let run = c.agent.commands.lock().unwrap().last().unwrap().clone();
    assert_eq!(run.program, ANTIGRAVITY_EXE);
    assert_eq!(run.args, ["models"]);
}

/// The model of the chosen agent is kept in OVS and given to the program; changing it starts the agent anew, changing the
/// other one's does not.
#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_model_reaches_the_agent() {
    let c = chat(Who::Claude).await;
    let put = |v: Value| {
        let core = &c.core;
        async move { core.api("PUT", "/api/settings", Some(v)).await }
    };
    assert!(c.core.get("/api/settings").await.json()["claudeModel"].is_null());
    assert_eq!(
        put(json!({ "claudeModel": "sonnet" })).await.json()["claudeModel"],
        "sonnet"
    );
    c.say("hi").await;
    c.until(ChatState::Ready).await;
    let model = |i: usize| {
        let spec = c.agent.spawns.lock().unwrap()[i].clone();
        let at = spec.args.iter().position(|a| a == "--model");
        at.map(|at| spec.args[at + 1].to_string_lossy().into_owned())
    };
    assert_eq!(model(0).as_deref(), Some("sonnet"));
    until("its name", || {
        c.hub().status().model.as_deref() == Some("claude-stand-in")
    })
    .await;

    put(json!({ "codexModel": "gpt-6-luna" })).await;
    assert_eq!(c.hub().status().state, ChatState::Ready, "not its own");
    put(json!({ "claudeModel": null })).await;
    assert_eq!(c.hub().status().state, ChatState::Idle);
    assert_eq!(c.hub().status().model, None);
    c.say("again").await;
    c.until(ChatState::Ready).await;
    assert_eq!(model(1).as_deref(), Some("default"));

    for bad in [
        json!(5),
        json!(""),
        json!("two words"),
        json!("-p"),
        json!("x".repeat(201)),
    ] {
        let r = put(json!({ "codexModel": bad })).await;
        assert_eq!(r.status, 400, "{bad}");
    }
    assert_eq!(
        c.core.get("/api/settings").await.json()["codexModel"],
        "gpt-6-luna"
    );
}

/// How much the chosen agent thinks goes the same way as its model.
#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_effort_reaches_the_agent() {
    let c = chat(Who::Claude).await;
    let put = |v: Value| {
        let core = &c.core;
        async move { core.api("PUT", "/api/settings", Some(v)).await }
    };
    let r = put(json!({ "claudeEffort": "max" })).await;
    assert_eq!(r.json()["claudeEffort"], "max");
    c.say("hi").await;
    c.until(ChatState::Ready).await;
    let effort = |i: usize| {
        let spec = c.agent.spawns.lock().unwrap()[i].clone();
        let at = spec.args.iter().position(|a| a == "--effort");
        at.map(|at| spec.args[at + 1].to_string_lossy().into_owned())
    };
    assert_eq!(effort(0).as_deref(), Some("max"));
    put(json!({ "codexEffort": "low" })).await;
    assert_eq!(c.hub().status().state, ChatState::Ready, "not its own");
    put(json!({ "claudeEffort": null })).await;
    assert_eq!(c.hub().status().state, ChatState::Idle);
    c.say("again").await;
    c.until(ChatState::Ready).await;
    assert_eq!(effort(1).as_deref(), Some("high"));
    for bad in [
        json!(5),
        json!(""),
        json!("two words"),
        json!("--bare"),
        json!("x".repeat(31)),
    ] {
        let r = put(json!({ "codexEffort": bad })).await;
        assert_eq!(r.status, 400, "{bad}");
    }
    let kept = c.core.get("/api/settings").await.json();
    assert_eq!(kept["codexEffort"], "low");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_programs_route_says_what_is_there_who_is_signed_in_and_who_pays() {
    let c = chat(Who::Claude).await;
    let get = || async { c.core.get("/api/chat/programs").await.json() };
    let v = get().await;
    assert_eq!(
        v["claude"],
        json!({ "state": "ready", "reason": null, "version": "9.8.7", "source": "installed", "signIn": "signedIn",
            "pays": "plan", "installUrl": Maker::Claude.install_url() })
    );
    assert_eq!(v["codex"]["signIn"], "signedIn");
    assert_eq!(v["codex"]["pays"], "plan");
    assert_eq!(
        v["antigravity"],
        json!({ "state": "ready", "reason": null, "version": "9.8.7", "source": "installed", "signIn": "signedIn",
            "pays": "plan", "installUrl": Maker::Antigravity.install_url() })
    );
    assert!(!v.to_string().contains("someone@example.com"), "{v}");
    assert_eq!(c.agent.spawned(), 0, "nothing is started to talk");

    c.agent.needs_auth.store(true, Ordering::SeqCst);
    let v = get().await;
    assert_eq!(
        (&v["claude"]["signIn"], &v["codex"]["signIn"]),
        (&json!("signedOut"), &json!("signedOut"))
    );
    assert_eq!(v["antigravity"]["signIn"], "signedOut");
    assert!(v["claude"]["pays"].is_null());

    // By key: the key decides, whatever the program's own sign-in says.
    c.settings(Settings {
        claude_auth: ClaudeAuth::ApiKey,
        ..Settings::default()
    });
    let v = get().await;
    assert_eq!(
        (&v["claude"]["signIn"], &v["claude"]["pays"]),
        (&json!("signedOut"), &json!("key"))
    );
    c.secrets.set("anthropic", "sk-1").unwrap();
    c.secrets.set("openai", "sk-2").unwrap();
    let v = get().await;
    assert_eq!(
        (&v["claude"]["signIn"], &v["claude"]["pays"]),
        (&json!("signedIn"), &json!("key"))
    );
    assert_eq!(
        (&v["codex"]["signIn"], &v["codex"]["pays"]),
        (&json!("signedIn"), &json!("key"))
    );
    assert!(!v.to_string().contains("sk-"));

    c.programs.set(Maker::Claude, Err(Problem::Missing));
    c.programs.set(
        Maker::Codex,
        Err(Problem::Refused {
            reason: Reason::CannotCheck,
            path: "x".into(),
        }),
    );
    let v = get().await;
    assert_eq!(v["claude"]["state"], "missing");
    assert_eq!(
        (&v["codex"]["state"], &v["codex"]["reason"]),
        (&json!("refused"), &json!("cannotCheck"))
    );
    assert_eq!(v["codex"]["signIn"], "unknown");
}

#[test]
fn the_sign_in_state_is_read_from_what_the_programs_say() {
    use SignInState::*;
    let g = antigravity::sign_in;
    assert_eq!(
        g(Some(0), "Signed in as a@b.c (Google OAuth)."),
        (SignedIn, Some("plan"))
    );
    assert_eq!(
        g(Some(0), "Signed in with a Gemini API key."),
        (SignedIn, Some("key"))
    );
    assert_eq!(g(Some(0), "Something new"), (SignedIn, None));
    assert_eq!(g(Some(1), "Not signed in."), (SignedOut, None));
    assert_eq!(
        g(Some(2), "flag provided but not defined: -status"),
        (Unknown, None)
    );
    assert_eq!(g(None, ""), (Unknown, None));
    let c = |s: &str| claude_sign_in(s);
    assert_eq!(
        c(r#"{"loggedIn":true,"authMethod":"claude.ai"}"#),
        (SignedIn, Some("plan"))
    );
    assert_eq!(
        c(r#"{"loggedIn":true,"authMethod":"api_key"}"#),
        (SignedIn, Some("key"))
    );
    assert_eq!(
        c(r#"{"loggedIn":true,"authMethod":"third_party"}"#),
        (SignedIn, Some("other"))
    );
    assert_eq!(c(r#"{"loggedIn":true}"#), (SignedIn, None));
    assert_eq!(
        c(r#"{"loggedIn":false,"authMethod":"none"}"#),
        (SignedOut, None)
    );
    assert_eq!(c("command not found"), (Unknown, None));
    assert_eq!(
        codex_sign_in(true, "Logged in using ChatGPT"),
        (SignedIn, Some("plan"))
    );
    assert_eq!(
        codex_sign_in(true, "Logged in using an API key - sk-***"),
        (SignedIn, Some("key"))
    );
    assert_eq!(
        codex_sign_in(
            false,
            &format!("WARNING: {}\nNot logged in\n", "x".repeat(500))
        ),
        (SignedOut, None)
    );
    assert_eq!(codex_sign_in(false, "panic"), (Unknown, None));
    assert_eq!(codex_sign_in(true, "something new"), (Unknown, None));
}

/// Signed out before the first message: Claude Code's own sign-in runs, and the waiting message goes out after it.
#[tokio::test(flavor = "multi_thread")]
async fn claude_signs_in_and_the_waiting_message_goes_out() {
    let c = chat(Who::Claude).await;
    c.agent.needs_auth.store(true, Ordering::SeqCst);
    c.agent.login_fails.store(true, Ordering::SeqCst);
    c.agent.turn(vec![Do::Chunk("done")]);
    c.say("hello").await;
    c.until(ChatState::NeedsSignIn).await;
    let hub = c.hub();
    assert_eq!(hub.status().queued, 1);
    hub.sign_in("claude-ai-login").await.unwrap();
    until("the reason it failed", || hub.status().error.is_some()).await;
    assert_eq!(hub.status().state, ChatState::NeedsSignIn);
    assert!(hub.status().error.unwrap().contains("refused"));

    c.agent.login_fails.store(false, Ordering::SeqCst);
    hub.sign_in("claude-ai-login").await.unwrap();
    until("the answer", || c.said("done")).await;
    c.until(ChatState::Ready).await;
    assert_eq!(c.agent.prompts(), ["hello"]);
    let run = c.agent.commands.lock().unwrap()[1].clone();
    assert_eq!(run.program, CLAUDE_EXE);
    assert_eq!(run.args, ["auth", "login", "--claudeai"]);
    assert!(run.env_remove.iter().any(|k| k == "ANTHROPIC_API_KEY"));
}

/// A browser window left open must not block: another way can be chosen, and the first one's end changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn another_sign_in_can_be_chosen_while_one_waits() {
    let c = chat(Who::Claude).await;
    c.agent.needs_auth.store(true, Ordering::SeqCst);
    c.agent.login_waits.store(true, Ordering::SeqCst);
    c.say("hello").await;
    c.until(ChatState::NeedsSignIn).await;
    let hub = c.hub();
    hub.sign_in("claude-ai-login").await.unwrap();
    until("the first", || c.agent.commands.lock().unwrap().len() == 1).await;
    c.agent.login_waits.store(false, Ordering::SeqCst);
    hub.sign_in("console-login").await.unwrap();
    c.until(ChatState::Ready).await;
    let last = c.agent.commands.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.args, ["auth", "login", "--console"]);
    assert!(hub.status().error.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_signs_in_in_the_browser_or_with_a_code() {
    for method in ["chat-gpt", "chat-gpt-device-code"] {
        let c = chat(Who::Codex).await;
        c.agent.needs_auth.store(true, Ordering::SeqCst);
        c.agent.turn(vec![Do::Chunk("done")]);
        c.say("hello").await;
        c.until(ChatState::NeedsSignIn).await;
        c.hub().sign_in(method).await.unwrap();
        until("the answer", || c.said("done")).await;
        c.until(ChatState::Ready).await;
        assert_eq!(c.agent.spawned(), 1, "the same program goes on");
        let notice = c
            .hub()
            .transcript()
            .into_iter()
            .find(|e| e.role == EntryRole::Notice)
            .unwrap()
            .text;
        let opened: Vec<String> = c
            .agent
            .commands
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.args.last().unwrap().to_string_lossy().into_owned())
            .collect();
        if method == "chat-gpt" {
            assert_eq!(opened, ["https://auth.openai.com/oauth/authorize?x=1"]);
        } else {
            assert!(notice.contains("ABCD-1234"), "{notice}");
            assert!(
                notice.contains("https://auth.openai.com/codex/device"),
                "{notice}"
            );
            assert!(opened.is_empty());
        }
    }
}

/// The sign-in runs out in the middle: the message waits, and goes out again in the same conversation.
#[tokio::test(flavor = "multi_thread")]
async fn signed_out_in_the_middle_the_message_is_sent_again() {
    for (who, method) in [
        (Who::Claude, "claude-ai-login"),
        (Who::Codex, "chat-gpt"),
        (Who::Other, "own"),
        (Who::Antigravity, "oauth-personal"),
    ] {
        let c = chat(who).await;
        if who == Who::Antigravity {
            *c.agent.auth_methods.lock().unwrap() = google_methods();
        }
        c.agent.turn(vec![Do::Chunk("first")]);
        c.say("one").await;
        c.until(ChatState::Ready).await;
        c.agent.turn(vec![Do::SignedOut]);
        c.agent.turn(vec![Do::Chunk("second")]);
        c.say("two").await;
        c.until(ChatState::NeedsSignIn).await;
        assert_eq!(c.hub().status().queued, 1, "{who:?}");
        c.hub().sign_in(method).await.unwrap();
        until("the answer", || c.said("second")).await;
        c.until(ChatState::Ready).await;
        assert_eq!(c.agent.prompts(), ["one", "two", "two"], "{who:?}");
        assert_eq!(c.agent.fresh(), 1, "{who:?}: the same conversation");
    }
}

/// The API key is chosen but none is stored: the plan is never used in its place.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_key_chosen_and_none_stored_nothing_starts_until_there_is_one() {
    let c = chat(Who::Claude).await;
    c.settings(Settings {
        claude_auth: ClaudeAuth::ApiKey,
        ..Settings::default()
    });
    c.agent.turn(vec![Do::Chunk("hi")]);
    c.say("hello").await;
    c.until(ChatState::NeedsSignIn).await;
    let m = serde_json::to_value(c.hub().status().auth_methods).unwrap();
    assert_eq!(
        m[0]["kind"],
        json!({ "type": "apiKey", "provider": "anthropic" })
    );
    assert_eq!(m.as_array().unwrap().len(), 1);
    assert_eq!(c.agent.spawned(), 0);
    c.core
        .api(
            "PUT",
            "/api/agent-keys/anthropic",
            Some(json!({ "key": "sk-9" })),
        )
        .await;
    c.until(ChatState::Ready).await;
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    let has = |k: &str, v: &str| spawn.env.contains(&(k.into(), v.into()));
    assert!(has("ANTHROPIC_API_KEY", "sk-9"));
    // The person's own slow tool servers do not hold the first answer for half a minute.
    assert!(has("CLAUDE_CODE_MCP_STARTUP_WAIT_MS", "5000"));
    // Git is not asked about a project: its settings can name programs.
    assert!(has("CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS", "1"));
    assert!(
        !format!("{spawn:?}").contains("sk-9"),
        "not in a log either"
    );
}

/// On the plan a stored key is not passed, and one in OVS's own environment is taken away.
#[tokio::test(flavor = "multi_thread")]
async fn on_the_plan_a_stored_key_is_never_passed() {
    let c = chat(Who::Claude).await;
    c.secrets.set("anthropic", "sk-9").unwrap();
    c.agent.turn(vec![Do::Chunk("hi")]);
    c.say("hello").await;
    c.until(ChatState::Ready).await;
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert!(!spawn.env.iter().any(|(_, v)| v == "sk-9"));
    assert!(spawn.env_remove.iter().any(|k| k == "ANTHROPIC_API_KEY"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_openai_key_reaches_codex_in_a_variable_of_its_own() {
    let c = chat(Who::Codex).await;
    c.secrets.set("openai", "sk-7").unwrap();
    c.agent.turn(vec![Do::Chunk("hi")]);
    c.say("hello").await;
    c.until(ChatState::Ready).await;
    let spawn = c.agent.spawns.lock().unwrap()[0].clone();
    assert_eq!(spawn.env, vec![(codex::KEY_VARIABLE.into(), "sk-7".into())]);
    let sent = c.agent.received.lock().unwrap().clone();
    assert!(
        !json!(sent).to_string().contains("sk-7"),
        "never in a message"
    );
    assert!(sent.iter().all(|m| m["method"] != "account/login/start"));
}

/// Broken, unknown and huge lines in the middle of an answer: the rest arrives, the core goes on.
#[tokio::test(flavor = "multi_thread")]
async fn rubbish_in_the_middle_of_an_answer_changes_nothing() {
    for who in [Who::Claude, Who::Codex, Who::Antigravity, Who::Other] {
        let c = chat(who).await;
        c.agent.turn(vec![
            Do::Chunk("one "),
            Do::Raw("{ not json".into()),
            Do::Raw("[]".into()),
            Do::Raw(format!("{{\"type\":\"unknown\",\"x\":\"{}\"}}", "y".repeat(3_000_000))),
            Do::Raw("{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":\"ovs-1\"}}".into()),
            Do::Chunk("two"),
        ]);
        c.say("go").await;
        c.until(ChatState::Ready).await;
        assert!(c.said("one two"), "{who:?}: {:?}", c.hub().transcript());
    }
}

/// An agent that does not stop when told to: the turn ends for the person, its program is ended, the next message goes on.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_does_not_stop_is_ended() {
    let c = chat(Who::Claude).await;
    c.agent.turn(vec![Do::Chunk("on it"), Do::Deaf]);
    c.agent.turn(vec![Do::Chunk("back")]);
    c.say("go").await;
    until("the answer", || c.said("on it")).await;
    c.hub().cancel().await;
    let hub = c.hub();
    let end = tokio::time::Instant::now() + Duration::from_secs(40);
    while hub.status().state == ChatState::Working {
        assert!(tokio::time::Instant::now() < end, "still working");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    c.say("again").await;
    until("the next answer", || c.said("back")).await;
    assert_eq!(c.agent.spawned(), 2);
    assert_eq!(
        c.starts()[1].resume.as_deref(),
        Some("s1"),
        "the same conversation"
    );
}

/// A limit or a bill: the reason is said in the agent's words, and the next message tries again.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_says_why() {
    for who in [Who::Claude, Who::Codex, Who::Antigravity, Who::Other] {
        let c = chat(who).await;
        c.agent.turn(vec![
            Do::Chunk("hm"),
            Do::Fail("You have reached your limit"),
        ]);
        c.agent.turn(vec![Do::Chunk("fine now")]);
        c.say("go").await;
        c.until(ChatState::Error).await;
        let why = c.hub().status().error.unwrap();
        assert!(
            why.contains("You have reached your limit"),
            "{who:?}: {why}"
        );
        c.say("again").await;
        until("the next answer", || c.said("fine now")).await;
        assert_eq!(c.agent.resumed(), ["s1"], "{who:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn thoughts_and_failed_steps_are_shown() {
    for who in [Who::Claude, Who::Codex, Who::Antigravity, Who::Other] {
        let c = chat(who).await;
        c.agent.turn(vec![
            Do::Thought("let me see"),
            Do::Tool {
                id: "t1",
                title: "Look",
            },
            Do::ToolDone {
                id: "t1",
                ok: false,
            },
        ]);
        c.say("go").await;
        c.until(ChatState::Ready).await;
        let t = c.hub().transcript();
        assert!(
            t.iter()
                .any(|e| e.role == EntryRole::Thought && e.text == "let me see")
        );
        let tool = t.iter().find_map(|e| e.tool.clone()).unwrap();
        assert_eq!(
            (tool.title.as_str(), tool.status.as_str()),
            ("Look", "failed"),
            "{who:?}"
        );
    }
}

/// "Always" is passed on for the conversation; nothing else is.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_for_the_conversation_reaches_the_agent() {
    for who in [Who::Claude, Who::Codex, Who::Antigravity, Who::Other] {
        let c = chat(who).await;
        c.agent
            .turn(vec![Do::AskCommand("ls"), Do::AskCommand("dir")]);
        c.say("go").await;
        let hub = c.hub();
        for (n, option) in [who.always(), who.once()].into_iter().enumerate() {
            let open = || {
                hub.transcript()
                    .into_iter()
                    .filter_map(|e| e.permission)
                    .filter(|p| p.outcome.is_none())
                    .map(|p| p.request_id)
                    .next()
            };
            until("a question", || open().is_some()).await;
            hub.answer_permission(&open().unwrap(), Some(option))
                .await
                .unwrap();
            until("the answer", || c.agent.answers().len() == n + 1).await;
        }
        c.until(ChatState::Ready).await;
        assert_eq!(c.agent.answers(), ["always", "once"], "{who:?}");
    }
}

// --- what an older OVS left ------------------------------------------------------------------------------------------

fn old_adapters(home: &std::path::Path) -> std::path::PathBuf {
    let f = home.join("agents/node_modules/@agentclientprotocol/x/index.js");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, "old").unwrap();
    f
}

#[tokio::test(flavor = "multi_thread")]
async fn the_old_adapters_go_once_the_new_link_has_worked() {
    let c = chat(Who::Claude).await;
    let home = c.core.home.path();
    old_adapters(home);
    std::fs::create_dir_all(home.join("runtime/node")).unwrap();
    c.programs.set(Maker::Claude, Err(Problem::Missing));
    c.say("hello").await;
    c.until(ChatState::Error).await;
    assert!(home.join("agents").is_dir(), "nothing worked yet");
    c.programs.set(Maker::Claude, Ok(()));
    c.agent.turn(vec![Do::Chunk("hi")]);
    c.say("hello").await;
    until("the folder is gone", || !home.join("agents").exists()).await;
    assert!(home.join("runtime/node").is_dir(), "the scenes' Node stays");
}

#[test]
fn a_folder_that_is_not_the_old_adapters_stays() {
    let t = Tmp::new("ovs-agents-");
    let mine = t.path().join("agents/notes.txt");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, "mine").unwrap();
    remove_old_adapters(t.path());
    assert!(mine.is_file());
}

#[test]
fn what_could_not_be_deleted_goes_the_next_time() {
    let t = Tmp::new("ovs-agents-");
    let left = t.path().join("agents-removed-1/node_modules/x.exe");
    std::fs::create_dir_all(left.parent().unwrap()).unwrap();
    std::fs::write(&left, "old").unwrap();
    assert!(remove_old_adapters(t.path()));
    assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
}

/// An older OVS may still have a file of it open: then all of it stays, for the next time.
#[cfg(windows)]
#[test]
fn adapters_in_use_stay_whole() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Tmp::new("ovs-agents-");
    let f = old_adapters(t.path());
    let other = f.with_file_name("other.js");
    std::fs::write(&other, "old").unwrap();
    // As a running program is held: others may read it, not delete it.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&f)
        .unwrap();
    assert!(!remove_old_adapters(t.path()));
    assert!(f.is_file() && other.is_file());
    drop(held);
    assert!(remove_old_adapters(t.path()));
    assert!(!t.path().join("agents").exists());
    assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
}
