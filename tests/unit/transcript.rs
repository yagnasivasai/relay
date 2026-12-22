use super::*;

#[test]
fn transcript_keeps_text_and_drops_split_control_sequences() {
    let mut parser = Parser::new();
    let mut text = String::new();
    let mut pending = false;
    let mut has_text = false;
    let mut output = Text {
        text: &mut text,
        pending_return: &mut pending,
        has_text: &mut has_text,
    };
    parser.advance(&mut output, b"$ echo hello\r");
    parser.advance(&mut output, b"\n\x1b[3");
    parser.advance(&mut output, b"2mhello\x1b[0m\r\n\x1b]52;c;payload");
    parser.advance(&mut output, b"\x07ready ");
    let wide = "世界".as_bytes();
    parser.advance(&mut output, &wide[..2]);
    parser.advance(&mut output, &wide[2..]);
    assert_eq!(text, "$ echo hello\nhello\nready 世界");
}
