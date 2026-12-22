use super::*;

#[test]
fn script_matches_across_ssh_chunks_and_sends_once() -> Result<()> {
    let mut runner = compile(&[
        LoginStep {
            expect: "".into(),
            send: "hello".into(),
            regex: false,
            optional: false,
        },
        LoginStep {
            expect: "ready [0-9]+>".into(),
            send: "whoami".into(),
            regex: true,
            optional: false,
        },
    ])?;
    assert_eq!(runner.feed(b""), [b"hello\n"]);
    assert!(runner.feed(b"rea").is_empty());
    assert_eq!(runner.feed(b"dy 12>"), [b"whoami\n"]);
    assert!(runner.feed(b"ready 12>").is_empty());
    Ok(())
}
