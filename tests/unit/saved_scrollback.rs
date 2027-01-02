use super::*;
use crate::PanelInfo;
use serde_json::json;
use std::fs;

#[test]
fn clear_only_removes_terminal_output_and_invalidates_running_windows() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(WORKSPACE_FILE);
    let logs = dir.path().join("session-logs");
    fs::create_dir(&logs)?;
    let log = logs.join("session.log");
    fs::write(&log, "recorded session")?;
    let terminal = |info| {
        json!({
            "panel_name": crate::terminal_view::PANEL_NAME,
            "info": PanelInfo::Panel(info),
            "children": [],
        })
    };
    let local = json!({"profile":"cmd","cwd":"C:\\work"});
    let ssh = json!({"profile":"ssh","remote_cwd":"/srv/work"});
    let mut layout = json!({"active":1,"tabs":[
        {"profile":"cmd","title":"Local","pinned":true,"dock":{"center":{
            "children":[
                terminal(json!({"profile":"cmd","cwd":"C:\\work","scrollback":"local output"})),
                terminal(json!({"profile":"ssh","remote_cwd":"/srv/work","scrollback":"ssh output"})),
            ]
        }}},
        {"profile":"other","dock":{"center":{"panel_name":"Other","info":{"panel":{"scrollback":"other metadata"}}}}}
    ]});
    write_json(&path, &layout)?;

    let initial = read_preference(&path)?;
    assert!(initial.can_capture(Some(0)));
    let cleared = clear_saved_scrollback(&path)?;
    assert!(cleared.enabled);
    assert!(!cleared.can_capture(Some(initial.generation)));
    assert!(cleared.can_capture(Some(cleared.generation)));
    layout["tabs"][0]["dock"]["center"]["children"][0] = terminal(local);
    layout["tabs"][0]["dock"]["center"]["children"][1] = terminal(ssh);
    assert_eq!(read_json::<Value>(&path)?, layout);
    assert_eq!(fs::read_to_string(log)?, "recorded session");

    let disabled = Preference {
        enabled: false,
        ..cleared
    };
    write_json(&path.with_file_name(PREFERENCE_FILE), &disabled)?;
    assert!(!read_preference(&path)?.can_capture(Some(cleared.generation)));
    assert!(!ScrollbackSettings::load(Some(path.clone())).enabled());
    assert!(!clear_saved_scrollback(&path)?.enabled);
    Ok(())
}

#[test]
fn clear_without_a_workspace_succeeds_and_invalid_json_is_preserved() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(WORKSPACE_FILE);
    let cleared = clear_saved_scrollback(&path)?;
    assert_eq!(cleared.generation, 1);
    assert!(!path.exists());

    fs::write(&path, "{")?;
    assert!(clear_saved_scrollback(&path).is_err());
    assert_eq!(fs::read_to_string(&path)?, "{");
    assert_eq!(read_preference(&path)?.generation, cleared.generation);
    Ok(())
}
