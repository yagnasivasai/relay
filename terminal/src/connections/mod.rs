//! Saved connection grouping, import, editing, and folder management.

use crate::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ProfileFolder {
    Local,
    Default,
    Other,
}

impl ProfileFolder {
    const ALL: [Self; 3] = [Self::Local, Self::Default, Self::Other];

    pub(crate) fn of(profile: &Profile) -> Self {
        match &profile.transport {
            Transport::Local { .. } => Self::Local,
            Transport::Ssh(_) => Self::Default,
            _ => Self::Other,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Local => "Local shells",
            Self::Default => saved_logins::DEFAULT_CONNECTION_FOLDER,
            Self::Other => "Other connections",
        }
    }
}

pub(crate) type ProfileGroups<T> = Vec<(String, Vec<(bool, T)>)>;

pub(crate) fn grouped_profiles<'a>(
    profiles: impl IntoIterator<Item = (bool, &'a Profile)>,
    saved: &SavedLogins,
    hide_empty_default: bool,
) -> ProfileGroups<&'a Profile> {
    let mut groups: ProfileGroups<_> = ProfileFolder::ALL
        .into_iter()
        .map(|folder| (folder.label().to_owned(), Vec::new()))
        .chain(saved.folders.iter().map(|name| (name.clone(), Vec::new())))
        .collect();
    for (managed, profile) in profiles {
        let folder = managed
            .then(|| saved.folder_for(&profile.id))
            .flatten()
            .unwrap_or_else(|| ProfileFolder::of(profile).label());
        if let Some((_, entries)) = groups.iter_mut().find(|(name, _)| name == folder) {
            entries.push((managed, profile));
        }
    }
    groups.retain(|(name, rows)| {
        !rows.is_empty()
            || (name == ProfileFolder::Default.label() && !hide_empty_default)
            || (saved.folders.contains(name) && !saved.hides_empty_folder(name))
    });
    groups
}

pub(crate) struct ConnectionFolderEditor {
    pub(crate) original: Option<String>,
    pub(crate) input: Entity<InputState>,
}

pub(crate) fn load_default_folder_visibility(path: &std::path::Path) -> bool {
    #[derive(Default, serde::Deserialize)]
    struct LegacyVisibility {
        hide_empty_ssh: bool,
        hide_empty_ec2: bool,
    }

    if let Ok(Some(hidden)) = read_json::<Option<bool>>(path) {
        return hidden;
    }
    if let Ok(Some(legacy)) = read_json::<Option<LegacyVisibility>>(
        &path.with_file_name("connection-folder-visibility.json"),
    ) {
        return legacy.hide_empty_ssh && legacy.hide_empty_ec2;
    }
    read_json(&path.with_file_name("hide-empty-connection-folders.json")).unwrap_or_default()
}

mod dialog;
pub(crate) use dialog::{ConnectionDividerDrag, DIVIDER, settings_sidebar_divider};
mod rows;

impl Workspace {
    pub(crate) fn remove_ssh_login(
        &mut self,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choice = window.prompt(
            PromptLevel::Warning,
            &format!("Remove SSH login {}?", profile.name),
            Some(
                "This removes the profile and its saved credential. Open sessions stay connected.",
            ),
            &["Cancel", "Remove"],
            cx,
        );
        cx.spawn(async move |view, cx| {
            if !matches!(choice.await, Ok(1)) {
                return;
            }
            let _ = view.update(cx, |workspace, cx| {
                workspace.login_status = Some(match workspace.saved_logins.remove(&profile.id) {
                    Ok(()) => {
                        workspace.login_editor = None;
                        "SSH login removed".into()
                    }
                    Err(error) => format!("Could not remove SSH login: {error:#}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn clear_import_notice(&mut self) {
        self.import_generation = self.import_generation.wrapping_add(1);
        self.import_notice = None;
        self._import_notice_timer = None;
    }

    pub(crate) fn toggle_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_connections_visible(cx) && !self.profiles_open {
            self.profiles_focus.focus(window, cx);
            return;
        }
        if !self.profiles_open {
            self.remember_focus(window, cx);
            self.connection_details_open = false;
        }
        self.connection_selection_task = None;
        self.profiles_open = !self.profiles_open;
        self.clear_import_notice();
        if self.profiles_open {
            self.profiles_focus.focus(window, cx);
            let workspace = cx.entity().downgrade();
            let target = window.window_handle();
            self._profiles_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let mods = event.keystroke.modifiers;
                if window.window_handle() == target
                    && event.keystroke.key == "tab"
                    && !mods.control
                    && !mods.alt
                    && !mods.platform
                {
                    let _ = workspace.update(cx, |workspace, cx| {
                        if workspace.profiles_open
                            && workspace.profiles_focus.contains_focused(window, cx)
                        {
                            workspace.step_profile_focus(mods.shift, window, cx);
                            cx.stop_propagation();
                        }
                    });
                }
            }));
        } else {
            self._profiles_keys = None;
            self.login_editor = None;
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn import_openssh_config(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.clear_import_notice();
        let generation = self.import_generation;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a trusted OpenSSH config file".into()),
        });
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let Some(path) = selection.await??.and_then(|paths| paths.into_iter().next()) else { return Ok(None) };
                let import = executor.spawn(async move { openssh_import::read(&path) }).await?;
                let shells = import.logins.iter().filter(|profile| matches!(&profile.transport,
                    Transport::Ssh(ssh) if ssh.proxy_command.as_ref().is_some_and(|command| command.shell.is_some())
                )).count();
                if shells > 0 {
                    let prompt = cx.update(|window, cx| window.prompt(
                        PromptLevel::Warning,
                        &format!("Import {shells} SSH profiles that run shell commands?"),
                        Some("Relay will run those ProxyCommands when you connect. Import them only from a config you trust."),
                        &["Cancel", "Import"],
                        cx,
                    ))?;
                    if !matches!(prompt.await, Ok(1)) { return Ok(None); }
                }
                Ok::<_, anyhow::Error>(Some(import))
            }.await;
            let _ = cx.update(|_, cx| view.update(cx, |workspace, cx| {
                let message = match result {
                    Ok(Some(import)) => match import.save(&mut workspace.saved_logins) {
                        Ok(summary) => summary,
                        Err(error) => format!("Could not save imported logins: {error:#}"),
                    },
                    Ok(None) => return,
                    Err(error) => format!("Could not import SSH logins: {error:#}"),
                };
                if (workspace.profiles_open || workspace.settings_connections_visible(cx))
                    && workspace.import_generation == generation {
                    workspace.import_notice = Some(message.into());
                    let delay = cx.background_executor().timer(Duration::from_secs(8));
                    workspace._import_notice_timer = Some(cx.spawn(async move |view, cx| {
                        delay.await;
                        let _ = view.update(cx, |workspace, cx| {
                            if workspace.import_generation == generation {
                                workspace.import_notice = None;
                                cx.notify();
                            }
                        });
                    }));
                }
                cx.notify();
            }));
        }).detach();
    }
}

pub(crate) mod launcher;
pub(crate) mod profiles;
pub(crate) mod saved;

mod directory;
mod editor;
