//! The messages waiting to be written: their order, and those left out.

use super::*;

fn next(unsaid: &mut Unsaid) -> Option<String> {
    unsaid.next().map(|said| String::from_utf8(said).unwrap())
}

/// Messages come out in the order they were said, and where some were left out
/// it says how many, once (say.rs `say`: "Once `WAITING` messages wait, the
/// next are left out, and how many is written in their place").
#[test]
fn messages_left_out_are_counted_where_they_would_have_been() {
    let mut unsaid = Unsaid::new();
    for n in 0..WAITING + 3 {
        unsaid.add(format!("{n}\n").into());
    }
    assert_eq!(next(&mut unsaid).as_deref(), Some("0\n"));
    unsaid.add("later\n".into());
    for n in 1..WAITING {
        assert_eq!(next(&mut unsaid), Some(format!("{n}\n")));
    }
    assert_eq!(next(&mut unsaid).as_deref(), Some("3 more messages weren't written\n"));
    assert_eq!(next(&mut unsaid).as_deref(), Some("later\n"));
    assert_eq!(next(&mut unsaid), None);
}

/// They're told though nothing is said after them (say.rs `Unsaid::next`).
#[test]
fn messages_left_out_last_are_counted_too() {
    let mut unsaid = Unsaid::new();
    for _ in 0..WAITING + 1 {
        unsaid.add("a line\n".into());
    }
    for _ in 0..WAITING {
        assert_eq!(next(&mut unsaid).as_deref(), Some("a line\n"));
    }
    assert_eq!(next(&mut unsaid).as_deref(), Some("1 more message wasn't written\n"));
    assert_eq!(next(&mut unsaid), None);
}
