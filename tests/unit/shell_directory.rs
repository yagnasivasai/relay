use super::*;

#[test]
fn split_osc_directory_report_is_decoded_and_validated() {
    let mut parser = alacritty_terminal::vte::Parser::new();
    let mut report = DirectoryReport::default();
    parser.advance(&mut report, b"output\x1b]7;file://remote/home/a%");
    assert!(report.0.is_none());
    parser.advance(&mut report, b"20b\x1b\\");
    assert_eq!(report.0.take().as_deref(), Some("/home/a b"));
    parser.advance(&mut report, b"\x1b]7;file:///tmp/%00\x07");
    assert!(report.0.is_none());
}
