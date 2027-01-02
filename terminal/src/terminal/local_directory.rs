use crate::profiles::{Profile, Transport};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub(crate) fn configure_shell(
    executable: &str,
    args: &mut Vec<String>,
    env: &mut HashMap<String, String>,
) {
    if !cfg!(windows) {
        return;
    }
    let Some(shell) = Path::new(executable)
        .file_stem()
        .and_then(|name| name.to_str())
    else {
        return;
    };
    match shell.to_ascii_lowercase().as_str() {
        "cmd" if args.is_empty() || args.iter().all(|arg| arg.eq_ignore_ascii_case("/d")) => {
            // Prefix the visible prompt with an OSC 9;9 report. CMD expands $P to its current path.
            let prompt = env
                .keys()
                .find(|key| key.eq_ignore_ascii_case("PROMPT"))
                .cloned();
            let visible = prompt
                .and_then(|key| env.remove(&key))
                .unwrap_or_else(|| "$P$G".into());
            env.insert("PROMPT".into(), format!("$E]9;9;$P$E\\{visible}"));
        }
        "powershell" | "pwsh"
            if args.is_empty()
                || args
                    .iter()
                    .all(|arg| arg.eq_ignore_ascii_case("-NoProfile")) =>
        {
            // Profiles load before -Command. Keep their prompt and emit a report for file locations.
            args.extend([
                "-NoExit".into(),
                "-Command".into(),
                POWERSHELL_PROMPT.into(),
            ]);
        }
        _ => {}
    }
}

const POWERSHELL_PROMPT: &str = r#"
$global:RelayOriginalPrompt = (Get-Command prompt -CommandType Function).ScriptBlock
function global:prompt {
    $visible = & $global:RelayOriginalPrompt
    $location = $ExecutionContext.SessionState.Path.CurrentLocation
    if ($location.Provider.Name -eq 'FileSystem') {
        [Console]::Write(([char]27 + ']9;9;' + $location.ProviderPath + [char]7))
    }
    $visible
}
"#;

pub(crate) fn absolute_path(report: &str) -> Option<PathBuf> {
    if report.bytes().any(|byte| byte.is_ascii_control()) {
        return None;
    }
    let path = if cfg!(windows) {
        // OSC 7 uses a leading slash before the drive letter.
        let path = report.strip_prefix('/').unwrap_or(report);
        let [drive, b':', b'/' | b'\\', ..] = path.as_bytes() else {
            return None;
        };
        if !drive.is_ascii_alphabetic() {
            return None;
        }
        Path::new(path)
    } else {
        Path::new(report)
    };
    path.is_absolute().then(|| path.to_owned())
}

pub(crate) fn panel_profile(info: &serde_json::Value) -> Option<&str> {
    info.as_str().or_else(|| info.get("profile")?.as_str())
}

pub(crate) fn restore_working_directory(profile: &mut Profile, info: &serde_json::Value) {
    if matches!(&profile.transport, Transport::Local { .. })
        && let Some(directory) = info
            .get("cwd")
            .and_then(serde_json::Value::as_str)
            .and_then(absolute_path)
        && directory.is_dir()
    {
        profile.cwd = Some(directory);
    }
}
