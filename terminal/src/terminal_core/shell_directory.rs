use alacritty_terminal::vte::Perform;

#[derive(Default)]
pub(super) struct DirectoryReport(pub Option<String>, pub(super) bool);

impl Perform for DirectoryReport {
    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        if let [b"9", b"9", parts @ ..] = params
            && self.1
        {
            let path = parts.join(&b';');
            let path = path
                .strip_prefix(b"\"")
                .and_then(|path| path.strip_suffix(b"\""))
                .unwrap_or(&path);
            if !path.is_empty()
                && path.len() <= 4096
                && !path.iter().any(u8::is_ascii_control)
                && let Ok(path) = std::str::from_utf8(path)
            {
                self.0 = Some(path.to_owned());
            }
            return;
        }
        let [b"7", uri] = params else { return };
        let Some(uri) = uri.strip_prefix(b"file://") else {
            return;
        };
        let Some(start) = uri.iter().position(|byte| *byte == b'/') else {
            return;
        };
        let mut path = Vec::new();
        let mut encoded = uri[start..].iter().copied();
        while let Some(byte) = encoded.next() {
            let value = if byte == b'%' {
                let mut hex = (&mut encoded).take(2);
                let Some(high) = hex.next().and_then(|b| (b as char).to_digit(16)) else {
                    return;
                };
                let Some(low) = hex.next().and_then(|b| (b as char).to_digit(16)) else {
                    return;
                };
                (high * 16 + low) as u8
            } else {
                byte
            };
            if value.is_ascii_control() {
                return;
            }
            path.push(value);
        }
        if path.len() <= 4096
            && let Ok(path) = String::from_utf8(path)
        {
            self.0 = Some(path);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/shell_directory.rs"]
mod tests;
