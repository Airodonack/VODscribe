//! The specs of `api_ts.rs`: what it lets by, what it finds and says, and
//! what it refuses to read, on pages written here; and that it holds what
//! the app answers.

use serde_json::json;

use super::*;
use crate::testkit::TestApp;

/// What's wrong with `answer` for the page `source`'s command "it".
fn found(source: &'static str, answer: Value) -> Vec<String> {
    Page::read(&[source]).differences("it", &answer)
}

fn fits(source: &'static str, answer: Value) -> bool {
    found(source, answer).is_empty()
}

#[test]
fn a_key_may_be_left_out_or_null_only_where_the_type_says_so() {
    let page = r#"
        /** A thing; not a { brace: "it" }. */
        export interface Thing { /** Its id; null: none. */ id: number; name?: string; // and
            end: number | null }
        invoke<Thing>("it", {})
    "#;
    assert!(fits(page, json!({ "id": 1, "name": "a", "end": 2.5 })));
    assert!(fits(page, json!({ "id": 1, "end": null })));
    assert_eq!(found(page, json!({ "id": 1 })), ["it.end is missing, declared number | null"]);
    assert_eq!(found(page, json!({ "id": 1, "name": null, "end": 2 })), ["it.name is null, declared string"]);
    assert_eq!(found(page, json!({ "id": 1, "end": "2" })), ["it.end is a string (\"2\"), declared number | null"]);
    assert_eq!(found(page, json!(null)), ["it is null, declared Thing"]);
}

#[test]
fn a_key_the_type_does_not_have_is_found_in_a_list_and_where_null_may_be() {
    let page = r#"invoke<{ id: number }[] | null>("it")"#;
    assert!(fits(page, json!(null)));
    assert_eq!(
        found(page, json!([{ "id": 1 }, { "id": true, "at": 3 }])),
        ["it[1].id is a boolean (true), declared number", "it[1].at is a number (3), not declared"]
    );
}

#[test]
fn unions_pairs_records_and_what_is_left_out_are_read() {
    assert!(fits(r#"invoke<| "a" | "b">("it")"#, json!("b")));
    assert_eq!(found(r#"invoke<"a" | "b">("it")"#, json!("c")), ["it is a string (\"c\"), declared \"a\" | \"b\""]);
    assert!(fits(r#"invoke<[number, string][][]>("it")"#, json!([[[1, "a"]], []])));
    assert_eq!(
        found(r#"invoke<[number, string]>("it")"#, json!([1])),
        ["it is a list of 1, declared [number, string]"]
    );
    let record = r#"invoke<Record<string, string[]>>("it")"#;
    assert!(fits(record, json!({ "play": ["k"], "stop": [] })));
    assert_eq!(found(record, json!({ "play": "k" })), ["it.play is a string (\"k\"), declared string[]"]);
    let left = r#"invoke<Exclude<"a" | "b", "b">>("it")"#;
    assert!(fits(left, json!("a")));
    assert!(!fits(left, json!("b")) && !fits(left, json!("c")));
    assert!(fits(r#"invoke<(string | null)[]>("it")"#, json!(["a", null])));
    assert!(fits(r#"invoke<void>("it")"#, json!(null)) && !fits(r#"invoke<void>("it")"#, json!(1)));
    assert!(!fits(r#"invoke<ArrayBuffer>("it")"#, json!([1])));
}

/// The keys of the interface it extends are its own too.
#[test]
fn an_interface_has_the_keys_of_the_one_it_extends() {
    let page = r#"
        export interface Mark { id: number; text: string | null }
        export interface AddedMark extends Mark { there: boolean }
        invoke<AddedMark>("it")
    "#;
    assert!(fits(page, json!({ "id": 1, "text": null, "there": true })));
    assert_eq!(found(page, json!({ "id": 1, "there": true })), ["it.text is missing, declared string | null"]);
    assert_eq!(found(page, json!({ "id": 1, "text": "a" })), ["it.there is missing, declared boolean"]);
}

/// A type that names itself, one of several objects told apart by a key:
/// what's wrong deep inside is said there.
#[test]
fn a_fault_inside_one_of_several_objects_is_said_where_it_is() {
    let page = r#"
        export type Node = { kind: "not"; item: Node } | { kind: "word"; text: string };
        invoke<Node | null>("it")
    "#;
    assert!(fits(page, json!({ "kind": "not", "item": { "kind": "word", "text": "a" } })));
    assert_eq!(
        found(page, json!({ "kind": "not", "item": { "kind": "word", "text": 1 } })),
        ["it.item.text is a number (1), declared string"]
    );
}

#[test]
#[should_panic(expected = "in a type of the page's")]
fn an_alias_that_goes_on_after_what_it_can_read_is_refused() {
    Page::read(&[r#"export type A = string extends B ? C : D; invoke<A>("it")"#]);
}

#[test]
#[should_panic(expected = "how many times the page declares the type A")]
fn a_type_two_files_declare_is_refused() {
    Page::read(&[r#"export type A = string; invoke<A>("it")"#, "export interface A { id: number }"]);
}

#[test]
#[should_panic(expected = "how many times the page declares the type A")]
fn a_type_no_file_declares_is_refused() {
    Page::read(&[r#"invoke<A>("it")"#]);
}

#[test]
#[should_panic(expected = "the page calls it with two types")]
fn a_command_called_with_two_types_is_refused() {
    Page::read(&[r#"invoke<string>("it"); invoke<string>("it"); invoke<number>("it")"#]);
}

#[test]
#[should_panic(expected = "a Record's keys can only be string")]
fn a_record_of_named_keys_is_refused() {
    Page::read(&[r#"invoke<Record<"a" | "b", string>>("it")"#]);
}

/// The page's own source is read, and what the app answers a test is held
/// against it (`TestApp::invoke`); a command the page doesn't call isn't.
#[test]
fn the_apps_answers_are_held_against_the_page() {
    let app = TestApp::new();
    app.add_site_vod("youtube", "x", "Stream", 60.0);
    let vods = app.invoke("list_vods", json!({})).unwrap();
    let mut renamed = vods.clone();
    let title = renamed[0].as_object_mut().unwrap().remove("title").unwrap();
    renamed[0]["name"] = title;
    assert_eq!(
        PAGE.differences("list_vods", &renamed),
        ["list_vods[0].title is missing, declared string", "list_vods[0].name is a string (\"Stream\"), not declared"]
    );
    assert_eq!(PAGE.differences("a_command_of_the_tests", &vods), Vec::<String>::new());
}
