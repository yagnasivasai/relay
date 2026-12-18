use super::*;

const ORIGINAL: &str = "Connections smoke folder";
const RENAMED: &str = "Renamed smoke folder";
const LOGIN: &str = "connections-smoke";

#[derive(Default)]
pub(super) struct Probe {
    points: RefCell<HashMap<&'static str, Point<Pixels>>>,
    launcher: RefCell<HashMap<String, Vec<String>>>,
    empty_ec2: Cell<bool>,
}

impl Global for Probe {}

impl Probe {
    pub(super) fn record_connections(&self, groups: &ProfileGroups<&Profile>) {
        self.empty_ec2.set(
            groups
                .iter()
                .any(|(name, entries)| name == ProfileFolder::Ec2.label() && entries.is_empty()),
        );
    }

    pub(super) fn record_launcher(&self, profiles: &ProfileGroups<Profile>) {
        self.launcher.replace(
            profiles
                .iter()
                .map(|(name, profiles)| {
                    (
                        name.clone(),
                        profiles
                            .iter()
                            .map(|(_, profile)| profile.id.clone())
                            .collect(),
                    )
                })
                .collect(),
        );
    }
}

pub(super) fn track(element: Div, control: &'static str, child: usize, cx: &App) -> Div {
    if !cx.has_global::<Probe>() {
        return element;
    }
    element.on_children_prepainted(move |bounds, _, cx| {
        if let Some(bounds) = bounds.get(child) {
            cx.global::<Probe>()
                .points
                .borrow_mut()
                .insert(control, bounds.center());
        }
    })
}

pub(super) fn run(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let result = check(workspace, cx).await;
            cx.update(|_, cx| {
                match result {
                    Ok(()) => {
                        println!(
                            "GPUI Connections rename, delete, empty EC2 group, and launcher passed"
                        );
                        println!("GPUI workspace smoke completed");
                    }
                    Err(error) => eprintln!("GPUI Connections smoke failed: {error:#}"),
                }
                cx.quit();
            })
        })
        .detach_and_log_err(cx);
}

async fn check(workspace: Entity<Workspace>, cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let saved: SavedLogins = toml::from_str(
        r#"
folders = ["Connections smoke folder"]
[[profiles]]
id = "connections-smoke"
name = "Disposable EC2 login"
[profiles.transport]
type = "ssh"
host = "fixture.invalid"
user = "fixture"
ec2_key_pair = true
[folder_by_login]
connections-smoke = "Connections smoke folder"
"#,
    )?;
    cx.update(|window, cx| {
        cx.set_global(Probe::default());
        cx.set_prompt_builder(|_, _, _, buttons, handle, window, cx| {
            let choice = buttons
                .iter()
                .position(|button| matches!(button.label().as_ref(), "Delete folder" | "Remove"));
            let prompt = cx.new(|cx| ConfirmFixture {
                focus: cx.focus_handle(),
            });
            let rendered = handle.with_view(prompt.clone(), window, cx);
            window.on_next_frame(move |_, cx| {
                prompt.update(cx, |_, cx| cx.emit(PromptResponse(choice.unwrap_or(0))));
            });
            rendered
        });
        workspace.update(cx, |workspace, cx| {
            workspace.saved_logins = saved.with_path(directory.path().join("ssh-logins.toml"));
            workspace.logins_writable = true;
            workspace.toggle_profiles(window, cx);
        });
    })?;

    click(cx, "folder actions").await?;
    press(cx, &["down", "enter"]).await?;
    cx.update(|window, cx| {
        let editor = workspace.read(cx).connection_folder_input.as_ref();
        anyhow::ensure!(
            editor.and_then(|editor| editor.original.as_deref()) == Some(ORIGINAL),
            "Rename folder did not open the folder editor"
        );
        editor
            .unwrap()
            .input
            .clone()
            .update(cx, |input, cx| input.set_value(RENAMED, window, cx));
        Ok::<_, anyhow::Error>(())
    })??;
    click(cx, "rename").await?;
    check_launcher(cx, &workspace, RENAMED, Some(LOGIN), ORIGINAL).await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "folder actions").await?;
    press(cx, &["up", "enter"]).await?;
    check_launcher(
        cx,
        &workspace,
        ProfileFolder::Ec2.label(),
        Some(LOGIN),
        RENAMED,
    )
    .await?;

    cx.update(|window, cx| workspace.update(cx, |view, cx| view.toggle_profiles(window, cx)))?;
    click(cx, "login actions").await?;
    press(cx, &["up", "enter"]).await?;
    settle(cx).await;
    cx.update(|_, cx| {
        anyhow::ensure!(
            workspace.read(cx).saved_logins.profiles.is_empty(),
            "The last EC2 login was not removed"
        );
        anyhow::ensure!(
            cx.global::<Probe>().empty_ec2.get(),
            "The EC2 group did not render empty"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    check_launcher(cx, &workspace, ProfileFolder::Ec2.label(), None, RENAMED).await?;
    Ok(())
}

async fn check_launcher(
    cx: &mut AsyncWindowContext,
    workspace: &Entity<Workspace>,
    group: &str,
    profile: Option<&str>,
    absent: &str,
) -> anyhow::Result<()> {
    settle(cx).await;
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| view.toggle_profiles(window, cx));
        let probe = cx.global::<Probe>();
        probe.launcher.borrow_mut().clear();
    })?;
    click(cx, "launcher").await?;
    settle(cx).await;
    cx.update(|_, cx| {
        let launcher = cx.global::<Probe>().launcher.borrow();
        anyhow::ensure!(
            launcher
                .get(group)
                .is_some_and(|ids| ids.iter().map(String::as_str).eq(profile)),
            "Expected {group} with {profile:?} in the launcher, got {launcher:?}"
        );
        anyhow::ensure!(
            !launcher.contains_key(absent),
            "{absent} stayed in the launcher"
        );
        Ok::<_, anyhow::Error>(())
    })??;
    press(cx, &["escape"]).await
}

async fn settle(cx: &AsyncWindowContext) {
    cx.background_executor()
        .timer(Duration::from_millis(160))
        .await;
}

async fn click(cx: &mut AsyncWindowContext, control: &str) -> anyhow::Result<()> {
    settle(cx).await;
    cx.update(|window, cx| {
        let position = cx
            .global::<Probe>()
            .points
            .borrow()
            .get(control)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Missing control: {control}"))?;
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        Ok(())
    })?
}

async fn press(cx: &mut AsyncWindowContext, keys: &[&'static str]) -> anyhow::Result<()> {
    settle(cx).await;
    cx.update(|window, cx| {
        for key in keys {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke::parse(key).expect("smoke keystroke"),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
    })
}

struct ConfirmFixture {
    focus: FocusHandle,
}

impl Focusable for ConfirmFixture {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PromptResponse> for ConfirmFixture {}

impl Render for ConfirmFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
