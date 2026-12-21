use alacritty_terminal::vte::{Params, Parser, Perform};
use std::{
    fs::File,
    io::{self, Write},
};

pub(crate) struct Transcript {
    file: File,
    parser: Parser,
    text: String,
    pending_return: bool,
    has_text: bool,
}

impl Transcript {
    pub(crate) fn new(file: File) -> Self {
        Self {
            file,
            parser: Parser::new(),
            text: String::with_capacity(8192),
            pending_return: false,
            has_text: false,
        }
    }

    pub(crate) fn record(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut output = Text {
            text: &mut self.text,
            pending_return: &mut self.pending_return,
            has_text: &mut self.has_text,
        };
        self.parser.advance(&mut output, bytes);
        let result = self.file.write_all(self.text.as_bytes());
        self.text.clear();
        result
    }
}

struct Text<'a> {
    text: &'a mut String,
    pending_return: &'a mut bool,
    has_text: &'a mut bool,
}

impl Text<'_> {
    fn newline(&mut self) {
        self.text.push('\n');
        *self.pending_return = false;
        *self.has_text = false;
    }
}

impl Perform for Text<'_> {
    fn print(&mut self, c: char) {
        if *self.pending_return && *self.has_text {
            self.newline();
        }
        *self.pending_return = false;
        *self.has_text = true;
        self.text.push(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => self.newline(),
            b'\r' => *self.pending_return = true,
            b'\t' => self.print('\t'),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, _: &Params, _: &[u8], _: bool, action: char) {
        // Keep redisplayed command lines readable without replaying cursor movement.
        if matches!(action, 'H' | 'f') && *self.has_text {
            *self.pending_return = true;
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/terminal_core/transcript.rs"]
mod tests;
