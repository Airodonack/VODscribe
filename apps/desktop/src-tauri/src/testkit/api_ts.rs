//! What the page expects of a command's answer, read from its own source:
//! the type api.ts gives `invoke` for the command, and the JSON the app
//! answers held against it. Every key the type declares is there, of its
//! kind (a key marked `?` may be left out, one `| null` may be null), and
//! nothing more is.
//!
//! Every answer a test gets through `TestApp::invoke` is held against it
//! (`hold`); a test may hold a value it made itself, for what no test's app
//! answers (`answers`).
//!
//! It reads only the TypeScript the page's answers are written in:
//! interfaces (and the one another `extends`), unions, lists, pairs, objects,
//! quoted words, `Record<string, …>` and `Exclude<…>`. Anything else in a type
//! an answer has fails every test that asks, naming it.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use serde::Serialize;
use serde_json::Value;

/// The page as the app is built with it: its files that call commands with
/// an answer, or declare an answer's type. Read once, for every test.
static PAGE: LazyLock<Page> = LazyLock::new(|| {
    Page::read(&[
        include_str!("../../../src/lib/api.ts"),
        include_str!("../../../src/lib/clipboardText.ts"),
        include_str!("../../../src/lib/embed.ts"),
        include_str!("../../../src/lib/stored.ts"),
    ])
});

/// `answer` is what the page declares for `command`, a command it calls.
#[track_caller]
pub(crate) fn answers(command: &str, answer: &impl Serialize) {
    assert!(PAGE.answers.contains_key(command), "the page gives no type for {command}'s answer");
    hold(command, &serde_json::to_value(answer).unwrap());
}

/// Fails unless `answer`, as the page got it, is what it declares for
/// `command`; a command it gives no type (only the tests call it, or its
/// answer isn't read) may answer anything.
#[track_caller]
pub(crate) fn hold(command: &str, answer: &Value) {
    let found = PAGE.differences(command, answer);
    assert!(found.is_empty(), "{command} doesn't answer what the page declares:\n{}", found.join("\n"));
}

/// What the page declares of the commands' answers.
struct Page {
    /// Each command's, by its name.
    answers: HashMap<&'static str, Type>,
    /// The types those name, by name.
    types: HashMap<String, Type>,
}

impl Page {
    /// The page whose files are `sources`. Panics at what it can't read, or
    /// could read two ways.
    fn read(sources: &[&'static str]) -> Page {
        let mut page = Page { answers: HashMap::new(), types: HashMap::new() };
        for &source in sources {
            for (at, invoke) in source.match_indices("invoke<") {
                let mut reader = Reader { rest: &source[at + invoke.len()..] };
                let kind = reader.any_of();
                reader.expect(">");
                reader.expect("(");
                let command = reader.token().trim_matches('"');
                page.add_named(&kind, sources);
                if let Some(before) = page.answers.insert(command, kind.clone()) {
                    assert_eq!(before, kind, "the page calls {command} with two types");
                }
            }
        }
        page
    }

    /// Adds the types `kind` names, and those they name.
    fn add_named(&mut self, kind: &Type, sources: &[&'static str]) {
        match kind {
            Type::Text(_) => {}
            Type::List(of) => self.add_named(of, sources),
            Type::Tuple(of) | Type::AnyOf(of) => of.iter().for_each(|kind| self.add_named(kind, sources)),
            Type::Object(fields) => fields.iter().for_each(|field| self.add_named(&field.kind, sources)),
            Type::Named(name, of) => {
                of.iter().for_each(|kind| self.add_named(kind, sources));
                if !BUILT_IN.contains(&name.as_str()) && !self.types.contains_key(name) {
                    let kind = declared(name, sources);
                    self.types.insert(name.clone(), kind.clone());
                    self.add_named(&kind, sources);
                }
            }
        }
    }

    /// Where `answer` isn't what the page declares for `command`, a line each.
    fn differences(&self, command: &str, answer: &Value) -> Vec<String> {
        self.answers.get(command).map(|kind| self.differ(kind, answer, command)).unwrap_or_default()
    }

    /// Where `value`, at `at`, isn't a `kind`.
    fn differ(&self, kind: &Type, value: &Value, at: &str) -> Vec<String> {
        let is = |fits: bool| {
            if fits { Vec::new() } else { vec![format!("{at} is {}, declared {kind}", kind_of(value))] }
        };
        match kind {
            Type::Named(name, of) => match name.as_str() {
                "string" => is(value.is_string()),
                "number" => is(value.is_number()),
                "boolean" => is(value.is_boolean()),
                "null" | "void" => is(value.is_null()),
                // Bytes, which aren't JSON (`TestApp::invoke_bytes`).
                "ArrayBuffer" => is(false),
                "unknown" => Vec::new(),
                "Record" => match value.as_object() {
                    Some(object) => {
                        object.iter().flat_map(|(key, v)| self.differ(&of[1], v, &format!("{at}.{key}"))).collect()
                    }
                    None => is(false),
                },
                "Exclude" => {
                    is(self.differ(&of[0], value, at).is_empty() && !self.differ(&of[1], value, at).is_empty())
                }
                _ => match &self.types[name] {
                    Type::Object(_) if !value.is_object() => is(false),
                    kind => self.differ(kind, value, at),
                },
            },
            Type::Text(text) => is(value.as_str() == Some(text.as_str())),
            Type::List(of) => match value.as_array() {
                Some(list) => {
                    list.iter().enumerate().flat_map(|(i, v)| self.differ(of, v, &format!("{at}[{i}]"))).collect()
                }
                None => is(false),
            },
            Type::Tuple(of) => match value.as_array() {
                Some(list) if list.len() == of.len() => {
                    let each = of.iter().zip(list).enumerate();
                    each.flat_map(|(i, (kind, v))| self.differ(kind, v, &format!("{at}[{i}]"))).collect()
                }
                _ => is(false),
            },
            Type::Object(fields) => {
                let Some(object) = value.as_object() else { return is(false) };
                let mut found = Vec::new();
                for field in fields {
                    let at = format!("{at}.{}", field.name);
                    match object.get(&field.name) {
                        Some(v) => found.extend(self.differ(&field.kind, v, &at)),
                        None if field.optional => {}
                        None => found.push(format!("{at} is missing, declared {}", field.kind)),
                    }
                }
                let more = object.iter().filter(|(key, _)| fields.iter().all(|field| field.name != **key));
                found.extend(more.map(|(key, v)| format!("{at}.{key} is {}, not declared", kind_of(v))));
                found
            }
            Type::AnyOf(kinds) => {
                let each: Vec<Vec<String>> = kinds.iter().map(|kind| self.differ(kind, value, at)).collect();
                if each.iter().any(Vec::is_empty) {
                    return Vec::new();
                }
                // What's wrong inside an object or a list, by the nearest it
                // could be; of a plain value, that it's none of them.
                let within = |found: &Vec<String>| found.iter().all(|line| !line.starts_with(&format!("{at} is ")));
                each.into_iter().filter(within).min_by_key(Vec::len).unwrap_or_else(|| is(false))
            }
        }
    }
}

/// `value`'s kind, and a plain one itself, for a failure to say.
fn kind_of(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => format!("a boolean ({value})"),
        Value::Number(_) => format!("a number ({value})"),
        Value::String(_) => format!("a string ({value})"),
        Value::Array(list) => format!("a list of {}", list.len()),
        Value::Object(_) => "an object".into(),
    }
}

/// A type as the page writes it.
#[derive(Clone, Debug, PartialEq)]
enum Type {
    /// `string`, `Vod`, `Record<string, string>`: a name, and what it's of.
    Named(String, Vec<Type>),
    /// `"cut"`.
    Text(String),
    /// `Vod[]`.
    List(Box<Type>),
    /// `[number, number]`.
    Tuple(Vec<Type>),
    /// `{ vod: Vod; created: boolean }`, or an interface.
    Object(Vec<Field>),
    /// `A | B`.
    AnyOf(Vec<Type>),
}

#[derive(Clone, Debug, PartialEq)]
struct Field {
    name: String,
    /// `name?`: it may be left out.
    optional: bool,
    kind: Type,
}

/// As the page writes it, on one line.
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let joined = |kinds: &[Type], by: &str| kinds.iter().map(Type::to_string).collect::<Vec<_>>().join(by);
        match self {
            Type::Named(name, of) if of.is_empty() => write!(f, "{name}"),
            Type::Named(name, of) => write!(f, "{name}<{}>", joined(of, ", ")),
            Type::Text(text) => write!(f, "{text:?}"),
            Type::List(of) if matches!(**of, Type::AnyOf(_)) => write!(f, "({of})[]"),
            Type::List(of) => write!(f, "{of}[]"),
            Type::Tuple(of) => write!(f, "[{}]", joined(of, ", ")),
            Type::AnyOf(kinds) => write!(f, "{}", joined(kinds, " | ")),
            Type::Object(fields) => {
                let field =
                    |field: &Field| format!("{}{}: {}", field.name, if field.optional { "?" } else { "" }, field.kind);
                write!(f, "{{ {} }}", fields.iter().map(field).collect::<Vec<_>>().join("; "))
            }
        }
    }
}

/// The names TypeScript has of its own that an answer's type may use.
const BUILT_IN: [&str; 9] =
    ["string", "number", "boolean", "null", "unknown", "void", "ArrayBuffer", "Record", "Exclude"];

/// The type `name`, declared once in `sources`.
fn declared(name: &str, sources: &[&'static str]) -> Type {
    let interface = format!("export interface {name} ");
    let alias = format!("export type {name} =");
    let mut found = Vec::new();
    for &source in sources {
        for (at, head) in source.match_indices(&interface) {
            let mut reader = Reader { rest: &source[at + head.len()..] };
            let mut fields = if reader.takes("extends") {
                let base = reader.token();
                let Type::Object(fields) = declared(base, sources) else {
                    panic!("{name} extends {base}, which isn't an interface")
                };
                fields
            } else {
                Vec::new()
            };
            reader.expect("{");
            fields.extend(reader.fields());
            found.push(Type::Object(fields));
        }
        for (at, head) in source.match_indices(&alias) {
            let mut reader = Reader { rest: &source[at + head.len()..] };
            found.push(reader.any_of());
            // What follows could make it another type.
            reader.expect(";");
        }
    }
    assert_eq!(found.len(), 1, "how many times the page declares the type {name}");
    found.remove(0)
}

/// The page's source from a type on, read a word or a sign at a time.
struct Reader {
    rest: &'static str,
}

impl Reader {
    /// The next word, quoted text or sign, left where it is; "" at the end.
    fn peek(&mut self) -> &'static str {
        loop {
            self.rest = self.rest.trim_start();
            let comment = if self.rest.starts_with("/*") {
                self.rest.find("*/").map(|end| end + 2)
            } else if self.rest.starts_with("//") {
                self.rest.find('\n')
            } else {
                break;
            };
            self.rest = &self.rest[comment.unwrap_or(self.rest.len())..];
        }
        let rest = self.rest;
        let in_word = |c: char| c.is_alphanumeric() || c == '_';
        let len = match rest.chars().next() {
            None => 0,
            Some('"') => rest[1..].find('"').expect("the text's closing quote") + 2,
            Some(c) if in_word(c) => rest.find(|c: char| !in_word(c)).unwrap_or(rest.len()),
            Some(c) => c.len_utf8(),
        };
        &rest[..len]
    }

    fn token(&mut self) -> &'static str {
        let token = self.peek();
        assert!(!token.is_empty(), "the page's source ends within a type");
        self.rest = &self.rest[token.len()..];
        token
    }

    /// Goes past `sign` if it's next, and says whether it was.
    fn takes(&mut self, sign: &str) -> bool {
        let next = self.peek() == sign;
        if next {
            self.token();
        }
        next
    }

    fn expect(&mut self, sign: &str) {
        let token = self.token();
        assert_eq!(token, sign, "in a type of the page's, before: {}", self.rest.lines().next().unwrap_or_default());
    }

    fn any_of(&mut self) -> Type {
        // A union on lines of its own begins with its sign.
        self.takes("|");
        let mut kinds = vec![self.one()];
        while self.takes("|") {
            kinds.push(self.one());
        }
        if kinds.len() == 1 { kinds.remove(0) } else { Type::AnyOf(kinds) }
    }

    fn one(&mut self) -> Type {
        let mut kind = match self.token() {
            "{" => Type::Object(self.fields()),
            "[" => Type::Tuple(self.listed("]")),
            "(" => {
                let inner = self.any_of();
                self.expect(")");
                inner
            }
            text if text.starts_with('"') => Type::Text(text.trim_matches('"').into()),
            name => {
                let of = if self.takes("<") { self.listed(">") } else { Vec::new() };
                if name == "Record" {
                    assert_eq!(of[0], Type::Named("string".into(), Vec::new()), "a Record's keys can only be string");
                }
                Type::Named(name.into(), of)
            }
        };
        while self.takes("[") {
            self.expect("]");
            kind = Type::List(Box::new(kind));
        }
        kind
    }

    /// Types with commas between them, to `end`.
    fn listed(&mut self, end: &str) -> Vec<Type> {
        let mut kinds = Vec::new();
        while !self.takes(end) {
            kinds.push(self.any_of());
            self.takes(",");
        }
        kinds
    }

    /// An object's fields, to its closing brace.
    fn fields(&mut self) -> Vec<Field> {
        let mut fields = Vec::new();
        while !self.takes("}") {
            let name = self.token().to_string();
            let optional = self.takes("?");
            self.expect(":");
            let kind = self.any_of();
            self.takes(";");
            fields.push(Field { name, optional, kind });
        }
        fields
    }
}

#[cfg(test)]
mod tests;
