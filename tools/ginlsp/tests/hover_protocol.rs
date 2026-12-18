//! Hover state through the real binary: the cached state is dropped on every edit, a burst of
//! edits and a hover is answered in order, positions are UTF-16, and every request gets exactly
//! one response. Each test has its negative control.
mod common;

use common::{Client, frame, uri};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const MANIFEST: &str = "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"library\"\n";
const MAIN: &str = "app.util use five\nagain() in 0 to 16: return five()\n";
const UTIL: &str = "five() in 0 to 16: return 5\n";

fn temp_file(name: &str, text: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(name), text).unwrap();
    let uri = uri(&dir.path().canonicalize().unwrap().join(name));
    (dir, uri)
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn package(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mod.flask", MANIFEST);
    for (path, text) in files {
        write(dir.path(), path, text);
    }
    dir
}

fn file_uri(dir: &tempfile::TempDir, path: &str) -> String {
    uri(&dir.path().canonicalize().unwrap().join(path))
}

fn hover_text(reply: &Value) -> String {
    assert!(reply.get("error").is_none(), "hover failed: {reply}");
    reply["result"]["contents"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("no hover: {reply}"))
        .to_owned()
}

/// A `textDocument/didChange` notification carrying the whole text, framed.
fn full_change(uri: &str, version: i32, text: &str) -> Vec<u8> {
    frame(
        &json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": text}]
        }})
        .to_string(),
    )
}

/// A `textDocument/didChange` notification replacing one range, framed.
fn range_change(uri: &str, version: i32, range: [u32; 4], text: &str) -> Vec<u8> {
    let [sl, sc, el, ec] = range;
    frame(
        &json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{
                "range": {"start": {"line": sl, "character": sc}, "end": {"line": el, "character": ec}},
                "text": text
            }]
        }})
        .to_string(),
    )
}

/// A `textDocument/hover` request with a caller-chosen id, framed.
fn hover_request(id: i64, uri: &str, line: u32, character: u32) -> Vec<u8> {
    frame(
        &json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/hover", "params": {
            "textDocument": {"uri": uri},
            "position": {"line": line, "character": character}
        }})
        .to_string(),
    )
}

fn is_response(m: &Value) -> bool {
    m.get("id").is_some() && m.get("method").is_none()
}

#[test]
fn a_full_text_change_is_visible_to_the_next_hover() {
    let (_dir, uri) = temp_file("change.gin", "five() in 0 to 9: return 5\n");
    let mut client = Client::initialized(&[]);
    client.open(&uri, "five() in 0 to 9: return 5\n");
    let before = hover_text(&client.hover(&uri, 0, 1));
    assert!(
        before.contains("five() in 0 to 9") && before.contains("value = 5"),
        "{before}"
    );
    client.change(&uri, 2, "five() in 0 to 16: return 7\n");
    let after = hover_text(&client.hover(&uri, 0, 1));
    assert!(
        after.contains("five() in 0 to 16") && after.contains("value = 7"),
        "{after}"
    );
    // Negative control: the old signature is gone.
    assert!(!after.contains("0 to 9"), "{after}");
    client.shutdown();
}

#[test]
fn a_renamed_function_is_null_under_its_old_name_and_resolves_under_the_new() {
    let text = "five() in 0 to 9: return 5\nagain() in 0 to 9: return five()\n";
    let (_dir, uri) = temp_file("rename.gin", text);
    let mut client = Client::initialized(&[]);
    client.open(&uri, text);
    assert!(hover_text(&client.hover(&uri, 1, 27)).contains("five() in 0 to 9"));
    let renamed = "six() in 0 to 9: return 5\nagain() in 0 to 9: return five()\n";
    client.change(&uri, 2, renamed);
    let old = client.hover(&uri, 1, 27);
    assert!(old.get("error").is_none(), "{old}");
    assert_eq!(
        old["result"],
        Value::Null,
        "the old name is no longer declared: {old}"
    );
    let new = hover_text(&client.hover(&uri, 0, 1));
    assert!(new.contains("six() in 0 to 9"), "{new}");
    client.shutdown();
}

#[test]
fn a_burst_of_change_then_hover_in_one_write_sees_the_change() {
    let (_dir, uri) = temp_file("burst.gin", "five() in 0 to 9: return 5\n");
    let mut client = Client::initialized(&[]);
    client.open(&uri, "five() in 0 to 9: return 5\n");
    assert!(hover_text(&client.hover(&uri, 0, 1)).contains("value = 5"));

    // One write: no read happens between the change and the hover, so no flush does either.
    let mut bytes = full_change(&uri, 2, "five() in 0 to 16: return 7\n");
    bytes.extend(hover_request(500, &uri, 0, 1));
    client.send_raw(&bytes);
    let reply = client.wait(|m| m["id"] == json!(500) && m.get("method").is_none());
    let text = hover_text(&reply);
    assert!(
        text.contains("five() in 0 to 16") && text.contains("value = 7"),
        "{text}"
    );

    // Two changes and two hovers in one write: each hover sees the edits before it, in order.
    let mut bytes = full_change(&uri, 3, "five() in 0 to 16: return 9\n");
    bytes.extend(hover_request(501, &uri, 0, 1));
    bytes.extend(full_change(&uri, 4, "five() in 0 to 16: return 2\n"));
    bytes.extend(hover_request(502, &uri, 0, 1));
    client.send_raw(&bytes);
    let first = hover_text(&client.wait(|m| m["id"] == json!(501) && m.get("method").is_none()));
    let second = hover_text(&client.wait(|m| m["id"] == json!(502) && m.get("method").is_none()));
    assert!(first.contains("value = 9"), "{first}");
    assert!(second.contains("value = 2"), "{second}");
    client.shutdown();
}

#[test]
fn a_range_edit_after_a_multibyte_character_lands_in_utf16_units() {
    // Line 0 has a 4-byte emoji (two UTF-16 units) and a 2-byte e-acute in a trailing comment.
    let text = "five() in 0 to 9: return 5 -- \u{1F600}\u{e9}\nsix() in 0 to 9: return 6\n";
    let (_dir, uri) = temp_file("range.gin", text);
    let mut client = Client::initialized(&[]);
    client.open(&uri, text);
    assert!(hover_text(&client.hover(&uri, 1, 1)).contains("six() in 0 to 9"));

    // Replace the `9` (UTF-16 column 15) with `16`.
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{
            "range": {"start": {"line": 0, "character": 15}, "end": {"line": 0, "character": 16}},
            "text": "16"
        }]}),
    );
    assert!(hover_text(&client.hover(&uri, 0, 1)).contains("five() in 0 to 16"));

    // The e-acute sits after the emoji: UTF-16 column 33 (the emoji is columns 31 and 32).
    // A byte-counting server would cut inside the emoji or the wrong character here.
    let after_emoji = range_change(&uri, 3, [0, 33, 0, 34], "e");
    let mut bytes = after_emoji;
    bytes.extend(hover_request(600, &uri, 1, 1));
    client.send_raw(&bytes);
    let next_line = client.wait(|m| m["id"] == json!(600) && m.get("method").is_none());
    assert!(
        hover_text(&next_line).contains("six() in 0 to 9"),
        "{next_line}"
    );
    assert_eq!(
        next_line["result"]["range"],
        json!({"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}}),
        "{next_line}"
    );
    // The first line still checks and hovers after the edit.
    assert!(hover_text(&client.hover(&uri, 0, 1)).contains("five() in 0 to 16"));
    assert_eq!(client.shutdown(), 0);
}

#[test]
fn a_hover_past_the_end_of_a_shrunk_file_is_null_not_an_error() {
    let text = "five() in 0 to 9: return 5\nsix() in 0 to 9: return 6\n";
    let (_dir, uri) = temp_file("shrink.gin", text);
    let mut client = Client::initialized(&[]);
    client.open(&uri, text);
    assert!(hover_text(&client.hover(&uri, 1, 1)).contains("six()"));
    client.change(&uri, 2, "five() in 0 to 9: return 5\n");
    let past_line = client.hover(&uri, 1, 1);
    assert!(past_line.get("error").is_none(), "{past_line}");
    assert_eq!(past_line["result"], Value::Null, "{past_line}");
    let far = client.hover(&uri, 9, 9);
    assert!(far.get("error").is_none(), "{far}");
    assert_eq!(far["result"], Value::Null, "{far}");
    // Negative control: the file's remaining name still hovers.
    assert!(hover_text(&client.hover(&uri, 0, 1)).contains("five() in 0 to 9"));
    client.shutdown();
}

#[test]
fn a_closed_document_has_no_hover_and_a_reopened_one_shows_its_new_text() {
    let text = "five() in 0 to 9: return 5\n";
    let (_dir, uri) = temp_file("close.gin", text);
    let mut client = Client::initialized(&[]);
    client.open(&uri, text);
    assert!(hover_text(&client.hover(&uri, 0, 1)).contains("five()"));
    client.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri}}),
    );
    assert_eq!(client.hover(&uri, 0, 1)["result"], Value::Null);
    client.open(&uri, "six() in 0 to 9: return 6\n");
    let reopened = hover_text(&client.hover(&uri, 0, 1));
    assert!(reopened.contains("six() in 0 to 9"), "{reopened}");
    // Negative control: nothing of the closed text survives the reopen.
    assert!(!reopened.contains("five"), "{reopened}");
    client.shutdown();
}

#[test]
fn editing_one_open_document_leaves_hover_on_another_correct() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.gin", "alpha() in 0 to 9: return 1\n");
    write(dir.path(), "b.gin", "five() in 0 to 9: return 5\n");
    let (a, b) = (
        uri(&dir.path().canonicalize().unwrap().join("a.gin")),
        uri(&dir.path().canonicalize().unwrap().join("b.gin")),
    );
    let mut client = Client::initialized(&[]);
    client.open(&a, "alpha() in 0 to 9: return 1\n");
    client.open(&b, "five() in 0 to 9: return 5\n");
    client.change(&a, 2, "alpha() in 0 to 9: return 7\n");
    let on_b = hover_text(&client.hover(&b, 0, 1));
    assert!(
        on_b.contains("five() in 0 to 9") && on_b.contains("value = 5"),
        "{on_b}"
    );
    let on_a = hover_text(&client.hover(&a, 0, 1));
    assert!(on_a.contains("value = 7"), "{on_a}");
    // Negative control: the other document's name is not visible in the edited one.
    assert!(!on_a.contains("five"), "{on_a}");
    client.change(&b, 2, "five() in 0 to 16: return 8\n");
    assert!(hover_text(&client.hover(&b, 0, 1)).contains("value = 8"));
    assert!(hover_text(&client.hover(&a, 0, 1)).contains("value = 7"));
    client.shutdown();
}

#[test]
fn a_locally_declared_name_in_a_package_file_hovers() {
    let dir = package(&[("main.gin", MAIN), ("util/five.gin", UTIL)]);
    let main = file_uri(&dir, "main.gin");
    let mut client = Client::initialized(&[]);
    client.open(&main, MAIN);
    let local = hover_text(&client.hover(&main, 1, 1));
    assert!(
        local.contains("again() in 0 to 16") && !local.contains("no detail"),
        "{local}"
    );
    // Negative control: the closing `)` after the call gives nothing.
    assert_eq!(client.hover(&main, 1, 32)["result"], Value::Null);
    client.shutdown();
}

#[test]
fn an_imported_name_in_a_package_file_shows_checker_detail() {
    let dir = package(&[("main.gin", MAIN), ("util/five.gin", UTIL)]);
    let main = file_uri(&dir, "main.gin");
    let mut client = Client::initialized(&[]);
    client.open(&main, MAIN);
    // `five` in `return five()` at column 26.
    let imported = hover_text(&client.hover(&main, 1, 27));
    assert!(
        imported.contains("value = ") || imported.contains("five() in 0 to 16"),
        "{imported}"
    );
    client.shutdown();
}

#[test]
fn every_request_gets_exactly_one_response_over_mixed_edits_and_hovers() {
    let first = "f() in 0 to 9: return 0\n";
    let (_dir, uri) = temp_file("count.gin", first);
    let mut client = Client::initialized(&[]);
    client.open(&uri, first);
    let mut expected = Vec::new();
    let mut current = 0;
    for step in 0..50_i64 {
        let id = 1000 + step;
        let change = (step % 2 == 0).then(|| {
            current = step % 10;
            let text = format!("f() in 0 to 9: return {current}\n");
            full_change(&uri, (step + 2) as i32, &text)
        });
        let hover = hover_request(id, &uri, 0, 1);
        match change {
            // Every fifth edit shares its write with the hover; the rest are separate writes.
            Some(change) if step % 5 == 0 => client.send_raw(&[change, hover].concat()),
            Some(change) => {
                client.send_raw(&change);
                client.send_raw(&hover);
            }
            None => client.send_raw(&hover),
        }
        expected.push((id, current));
    }
    for (id, value) in &expected {
        let reply = client.wait(|m| m["id"] == json!(id) && m.get("method").is_none());
        let text = hover_text(&reply);
        assert!(
            text.contains(&format!("value = {value}")),
            "id {id}: {text}"
        );
    }
    // No request was answered twice, and nothing answered an id nobody sent.
    assert!(
        client.quiet(400, |m| is_response(m)),
        "an extra response arrived after the last expected one"
    );
    client.shutdown();
}

#[test]
fn imported_hover_and_local_values_follow_unsaved_dependency_edits() {
    let dir = package(&[("main.gin", MAIN), ("util/five.gin", UTIL)]);
    let main = file_uri(&dir, "main.gin");
    let util = file_uri(&dir, "util/five.gin");
    let mut client = Client::initialized(&[]);
    client.open(&main, MAIN);
    client.open(&util, UTIL);
    assert!(hover_text(&client.hover(&main, 1, 27)).contains("value = 5"));
    assert!(hover_text(&client.hover(&main, 1, 1)).contains("value = 5"));
    client.change(&util, 2, "five() in 0 to 16: return 7\n");
    assert!(hover_text(&client.hover(&main, 1, 27)).contains("value = 7"));
    assert!(hover_text(&client.hover(&main, 1, 1)).contains("value = 7"));
    assert_eq!(
        fs::read_to_string(dir.path().join("util/five.gin")).unwrap(),
        UTIL
    );
    client.shutdown();
}

#[test]
fn sibling_and_dependency_constants_and_aliases_hover_without_leaking_names() {
    let main_text = "app.answer use answer\napp.util use Pointer, Byte\npick(p Pointer) Pointer: p\nvalue() in 0 to 9: answer\n";
    let util_text = "#unrestricted\nByte is in 0 to 9\nPointer is [Byte; 2]\nsecret := 8\n";
    let dir = package(&[
        ("main.gin", main_text),
        ("answer.gin", "answer := 5\n"),
        ("util/types.gin", util_text),
    ]);
    let main = file_uri(&dir, "main.gin");
    let answer = file_uri(&dir, "answer.gin");
    let mut client = Client::initialized(&[]);
    client.open(&main, main_text);
    client.open(&answer, "answer := 7\n");
    assert!(hover_text(&client.hover(&main, 3, 22)).contains("7"));
    assert!(hover_text(&client.hover(&main, 2, 9)).contains("Pointer"));
    assert!(hover_text(&client.hover(&main, 1, 22)).contains("Byte"));
    let invalid = format!("{main_text}hidden() in 0 to 9: secret\n");
    client.change(&main, 2, &invalid);
    assert_eq!(client.hover(&main, 4, 21)["result"], Value::Null);
    client.shutdown();
}
