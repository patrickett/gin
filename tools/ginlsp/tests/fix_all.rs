//! `source.fixAll.gin` through the real binary: offered only when the request asks for source
//! actions, one action removing every redundant `return` in the file, and advertised in the
//! capabilities.
mod common;

use common::{Client, uri};
use serde_json::{Value, json};
use std::fs;

const TWO_RETURNS: &str =
    "a(n in 0 to 9) in 0 to 9:\n    m: n\n    return m\n\nb(n in 0 to 9) in 0 to 9: return n\n";
const FIXED: &str = "a(n in 0 to 9) in 0 to 9:\n    m: n\n    m\n\nb(n in 0 to 9) in 0 to 9: n\n";

fn temp_file(name: &str, text: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(name), text).unwrap();
    let uri = uri(&dir.path().canonicalize().unwrap().join(name));
    (dir, uri)
}

fn whole_file() -> Value {
    json!({"start": {"line": 0, "character": 0}, "end": {"line": 6, "character": 0}})
}

fn code_actions(client: &mut Client, uri: &str, only: Option<Value>) -> Vec<Value> {
    let mut context = json!({"diagnostics": []});
    if let Some(only) = only {
        context["only"] = only;
    }
    let reply = client.request(
        "textDocument/codeAction",
        json!({"textDocument": {"uri": uri}, "range": whole_file(), "context": context}),
    );
    reply["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .clone()
}

#[test]
fn the_capability_advertises_the_action_kinds() {
    let mut client = Client::start();
    let reply = client.request(
        "initialize",
        json!({"processId": null, "rootUri": null, "capabilities": {}}),
    );
    let kinds = &reply["result"]["capabilities"]["codeActionProvider"]["codeActionKinds"];
    for kind in ["quickfix", "refactor.rewrite", "source.fixAll.gin"] {
        assert!(
            kinds.as_array().unwrap().iter().any(|k| k == kind),
            "{kinds}"
        );
    }
    client.notify("initialized", json!({}));
    assert_eq!(client.shutdown(), 0);
}

#[test]
fn fix_all_removes_every_redundant_return_when_source_actions_are_asked_for() {
    let (_dir, uri) = temp_file("fix_all.gin", TWO_RETURNS);
    let mut client = Client::initialized(&[]);
    client.open(&uri, TWO_RETURNS);
    assert_eq!(client.diagnostics(&uri).len(), 2);

    for only in [
        json!(["source.fixAll"]),
        json!(["source"]),
        json!(["source.fixAll.gin"]),
    ] {
        let actions = code_actions(&mut client, &uri, Some(only.clone()));
        assert_eq!(actions.len(), 1, "{only}: {actions:?}");
        assert_eq!(actions[0]["kind"], "source.fixAll.gin");
        assert_eq!(actions[0]["title"], "Fix all auto-fixable problems");
        let edits = actions[0]["edit"]["changes"][&uri].as_array().unwrap();
        assert_eq!(edits.len(), 2, "{edits:?}");
        assert!(edits.iter().all(|e| e["newText"] == ""), "{edits:?}");
        assert_eq!(
            edits[0]["range"],
            json!({"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 11}})
        );
    }

    let quick = code_actions(&mut client, &uri, Some(json!(["quickfix"])));
    assert!(
        quick.iter().all(|a| a["kind"] != "source.fixAll.gin"),
        "{quick:?}"
    );
    assert!(!quick.is_empty(), "quick fixes stay when asked for");

    assert!(
        code_actions(&mut client, &uri, None)
            .iter()
            .all(|a| a["kind"] != "source.fixAll.gin")
    );

    client.change(&uri, 2, FIXED);
    assert_eq!(client.diagnostics(&uri), Vec::<Value>::new());
    assert!(code_actions(&mut client, &uri, Some(json!(["source.fixAll"]))).is_empty());
    client.shutdown();
}
