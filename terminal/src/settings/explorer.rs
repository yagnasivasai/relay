//! Per-user File Explorer shell verbs.

use std::{ffi::OsString, io, path::Path};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const VERBS: [(&str, &str); 2] = [
    (r"Software\Classes\Directory\shell\Relay", "%1"),
    (r"Software\Classes\Directory\Background\shell\Relay", "%V"),
];

fn command(executable: &Path, placeholder: &str) -> OsString {
    let mut command = OsString::from("\"");
    command.push(executable);
    // The dot keeps a drive root's trailing backslash away from the closing quote.
    command.push(format!("\" --directory \"{placeholder}\\.\""));
    command
}

pub(crate) fn enabled() -> io::Result<bool> {
    let executable = std::env::current_exe()?;
    let user = RegKey::predef(HKEY_CURRENT_USER);
    for (key, placeholder) in VERBS {
        match user
            .open_subkey(format!(r"{key}\command"))
            .and_then(|key| key.get_value::<OsString, _>(""))
        {
            Ok(value) if value == command(&executable, placeholder) => {}
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

pub(crate) fn set_enabled(enabled: bool) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let executable = std::env::current_exe()?;
        let mut icon = OsString::from("\"");
        icon.push(&executable);
        icon.push("\",0");
        for (key, placeholder) in VERBS {
            let (verb, _) = user.create_subkey(key)?;
            let (subkey, _) = verb.create_subkey("command")?;
            subkey.set_value("", &command(&executable, placeholder))?;
            verb.set_value("", &"Open with Relay")?;
            verb.set_value("Icon", &icon)?;
        }
    } else {
        for (key, _) in VERBS {
            if let Err(error) = user.delete_subkey_all(key)
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
        }
    }
    // SAFETY: an association-change notification takes no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}
