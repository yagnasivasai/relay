//! Built-in shells, startup profiles, and connection launcher menus.

use crate::*;

pub(crate) fn quick_shells() -> &'static [Profile] {
    static SHELLS: std::sync::OnceLock<Vec<Profile>> = std::sync::OnceLock::new();
    SHELLS.get_or_init(|| {
        if !cfg!(windows) {
            return Vec::new();
        }
        let local = |id: &str, name: &str, command: String, args: Vec<String>| Profile {
            id: format!("builtin-{id}"),
            name: name.into(),
            cwd: None,
            env: Default::default(),
            color_scheme: None,
            scrollback: 25_000,
            transport: Transport::Local { command, args },
        };
        let mut shells = vec![
            local("cmd", "cmd", "cmd.exe".into(), vec![]),
            local("powershell", "PowerShell", "powershell.exe".into(), vec![]),
        ];
        let paths = std::env::var_os("PATH").unwrap_or_default();
        if let Some(pwsh) = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .map(|root| root.join("PowerShell/7/pwsh.exe"))
            .into_iter()
            .chain(std::env::split_paths(&paths).map(|entry| entry.join("pwsh.exe")))
            .find(|path| path.is_file())
        {
            shells.push(local(
                "pwsh",
                "PowerShell 7",
                pwsh.to_string_lossy().into_owned(),
                vec![],
            ));
        }
        let git = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .flat_map(|root| {
                [
                    root.join("Git/bin/bash.exe"),
                    root.join("Programs/Git/bin/bash.exe"),
                ]
            })
            .chain(
                std::env::split_paths(&paths)
                    .filter(|entry| entry.join("git.exe").is_file())
                    .filter_map(|entry| entry.parent().map(|root| root.join("bin/bash.exe"))),
            )
            .find(|path| path.is_file());
        if let Some(git) = git {
            shells.push(local(
                "git-bash",
                "git",
                git.to_string_lossy().into_owned(),
                vec!["--login".into(), "-i".into()],
            ));
        }
        shells
    })
}

impl Workspace {
    pub(crate) fn launcher_profiles(&self) -> Vec<(bool, Profile)> {
        let mut profiles: Vec<_> = self
            .profiles
            .profiles
            .iter()
            .map(|profile| (false, profile.clone()))
            .chain(
                self.saved_logins
                    .profiles
                    .iter()
                    .map(|profile| (true, profile.clone())),
            )
            .collect();
        for shell in quick_shells() {
            if !profiles.iter().any(|(_, profile)| {
                profile.id == shell.id || (shell.id == "builtin-cmd" && profile.id == "cmd")
            }) {
                profiles.push((false, shell.clone()));
            }
        }
        profiles.sort_by_key(|(_, profile)| {
            self.recent_profiles
                .iter()
                .position(|id| id == &profile.id)
                .unwrap_or(usize::MAX)
        });
        profiles
    }

    pub(crate) fn record_profile_use(&mut self, id: &str) {
        if self
            .recent_profiles
            .first()
            .is_some_and(|recent| recent == id)
        {
            return;
        }
        self.recent_profiles.retain(|recent| recent != id);
        self.recent_profiles.insert(0, id.to_owned());
        if let Some(path) = &self.recent_profiles_path
            && let Err(error) = write_json(path, &self.recent_profiles)
        {
            eprintln!("Could not save recent profiles: {error:#}");
        }
    }

    pub(crate) fn default_launch_profile(&self) -> Profile {
        self.startup_profile_id
            .as_deref()
            .and_then(|id| {
                self.profiles
                    .profiles
                    .iter()
                    .chain(&self.saved_logins.profiles)
                    .find(|profile| profile.id == id)
                    .cloned()
                    .or_else(|| {
                        let shell = quick_shells().iter().find(|shell| shell.id == id)?;
                        if shell.id == "builtin-cmd"
                            && self
                                .profiles
                                .profiles
                                .iter()
                                .chain(&self.saved_logins.profiles)
                                .any(|profile| profile.id == "cmd")
                        {
                            return None;
                        }
                        Some(shell.clone())
                    })
            })
            .unwrap_or_else(|| self.profiles.default_profile().clone())
    }

    pub(crate) fn open_default_profile(
        &mut self,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(self.default_launch_profile(), placement, window, cx);
    }

    pub(crate) fn set_startup_profile(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self
            .startup_profile_path
            .as_deref()
            .ok_or_else(|| {
                std::io::Error::other("Windows local application data path is unavailable").into()
            })
            .and_then(|path| write_json(path, &id))
        {
            let message = format!("{error:#}");
            drop(window.prompt(
                PromptLevel::Warning,
                "Could not save startup profile",
                Some(&message),
                &["OK"],
                cx,
            ));
            return;
        }
        self.startup_profile_id = id;
        cx.notify();
    }

    pub(crate) fn launcher_profile_groups(&self) -> ProfileGroups<Profile> {
        let profiles = self.launcher_profiles();
        grouped_profiles(
            profiles
                .iter()
                .map(|(managed, profile)| (*managed, profile)),
            &self.saved_logins,
            self.hide_empty_default_folder,
        )
        .into_iter()
        .map(|(name, rows)| {
            (
                name,
                rows.into_iter()
                    .map(|(managed, profile)| (managed, profile.clone()))
                    .collect(),
            )
        })
        .collect()
    }

    pub(crate) fn quick_launch_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        Button::new("quick-launch")
            .track_focus(&self.launcher_focus)
            .ghost()
            .small()
            .icon(Icon::new(IconName::ChevronDown))
            .tooltip_with_action(
                "Profiles and open tabs",
                &FocusWorkspaceLauncher,
                Some("Workspace"),
            )
            .accessibility_label("Profiles and open tabs")
            .dropdown_menu(move |menu, window, cx| {
                let Some(view) = workspace.upgrade() else {
                    return menu;
                };
                let state = view.read(cx);
                let profiles = state.launcher_profile_groups();
                if let Some(probe) = cx.try_global::<connections_smoke::Probe>() {
                    probe.record_launcher(&profiles);
                }
                let active = state.active;
                let tabs: Vec<_> = state
                    .tabs
                    .iter()
                    .map(|tab| (tab.id(), tab.title().to_owned()))
                    .collect();
                let menu = Self::profile_folders(menu, &profiles, &workspace, None, window, cx);
                let terminal_focus = view.read(cx).tabs.get(active).and_then(|tab| {
                    let tab = tab.terminal()?;
                    terminal_target(tab.dock.read(cx), window, cx, tab.last_focus.as_ref())
                        .map(|(_, _, focus)| focus)
                });
                let right_focus = terminal_focus.clone();
                let right_profiles = profiles.clone();
                let right_workspace = workspace.clone();
                let down_profiles = profiles;
                let down_workspace = workspace.clone();
                let kubernetes_workspace = workspace.clone();
                menu.submenu_with_icon(
                    Some(Icon::default().path("icons/folder.svg")),
                    "Kubernetes",
                    window,
                    cx,
                    move |menu, _, _| {
                        let workspace = kubernetes_workspace.clone();
                        menu.item(PopupMenuItem::new("Open dashboard").on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    workspace.open_kubernetes(window, cx);
                                });
                            },
                        ))
                    },
                )
                .submenu("Split right", window, cx, move |menu, window, cx| {
                    Self::profile_folders(
                        menu,
                        &right_profiles,
                        &right_workspace,
                        Some((Placement::Right, right_focus.clone())),
                        window,
                        cx,
                    )
                })
                .submenu("Split down", window, cx, move |menu, window, cx| {
                    Self::profile_folders(
                        menu,
                        &down_profiles,
                        &down_workspace,
                        Some((Placement::Bottom, terminal_focus.clone())),
                        window,
                        cx,
                    )
                })
                .submenu("Open tabs", window, cx, {
                    let workspace = workspace.clone();
                    move |menu, _, _| Self::tab_switcher_items(menu, &tabs, active, &workspace)
                })
            })
    }
}

impl Workspace {
    fn profile_folders(
        mut menu: PopupMenu,
        profiles: &ProfileGroups<Profile>,
        workspace: &WeakEntity<Self>,
        split: Option<(Placement, Option<FocusHandle>)>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        for (folder, entries) in profiles {
            let entries = entries.clone();
            let workspace = workspace.clone();
            let split = split.clone();
            menu = menu.submenu_with_icon(
                Some(Icon::default().path("icons/folder.svg")),
                folder.clone(),
                window,
                cx,
                move |menu, _, _| {
                    if entries.is_empty() {
                        menu.item(PopupMenuItem::new("No saved connections").disabled(true))
                    } else {
                        Self::shell_menu_items(menu, &entries, &workspace, split.clone())
                    }
                },
            );
        }
        menu
    }

    fn shell_menu_items(
        mut menu: PopupMenu,
        profiles: &[(bool, Profile)],
        workspace: &WeakEntity<Self>,
        split: Option<(Placement, Option<FocusHandle>)>,
    ) -> PopupMenu {
        for (managed, profile) in profiles {
            let profile = profile.clone();
            let managed = *managed;
            let workspace = workspace.clone();
            let split = split.clone();
            menu = menu.item(
                PopupMenuItem::new(profile.name.clone())
                    .icon(appearance::profile_icon(&profile.transport))
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            if let Some((_, Some(focus))) = &split {
                                focus.focus(window, cx);
                            }
                            workspace.open_selected_profile(
                                profile.clone(),
                                managed,
                                split.as_ref().map(|(placement, _)| *placement),
                                window,
                                cx,
                            );
                        });
                    }),
            );
        }
        menu
    }
}
