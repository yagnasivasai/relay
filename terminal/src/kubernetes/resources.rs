use crate::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Resource {
    #[default]
    Pods,
    Deployments,
    Services,
    StatefulSets,
    DaemonSets,
    Jobs,
    Ingresses,
    Events,
    Namespaces,
    Nodes,
}

impl Resource {
    const ALL: [Self; 10] = [
        Self::Pods,
        Self::Deployments,
        Self::Services,
        Self::StatefulSets,
        Self::DaemonSets,
        Self::Jobs,
        Self::Ingresses,
        Self::Events,
        Self::Namespaces,
        Self::Nodes,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Pods => "pods",
            Self::Deployments => "deployments",
            Self::Services => "services",
            Self::StatefulSets => "statefulsets",
            Self::DaemonSets => "daemonsets",
            Self::Jobs => "jobs",
            Self::Ingresses => "ingresses",
            Self::Events => "events",
            Self::Namespaces => "namespaces",
            Self::Nodes => "nodes",
        }
    }

    fn namespaced(self) -> bool {
        !matches!(self, Self::Namespaces | Self::Nodes)
    }

    fn plan(
        self,
        namespace: &str,
        name: &str,
        action: Action,
    ) -> anyhow::Result<kubernetes::RunPlan> {
        let resource = self.key();
        let namespace = namespace.trim();
        let name = name.trim();
        let word = |word: &str| {
            !word.is_empty()
                && word.len() <= 253
                && word.as_bytes()[0].is_ascii_alphanumeric()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        };
        anyhow::ensure!(
            !self.namespaced() || namespace.is_empty() || word(namespace),
            "Enter a single namespace"
        );
        anyhow::ensure!(
            matches!(action, Action::List) || word(name),
            "Enter a resource name"
        );

        let verb = if matches!(action, Action::Describe) {
            "describe"
        } else {
            "get"
        };
        let mut args = vec![verb.into(), resource.into()];
        if !matches!(action, Action::List) {
            args.push(name.into());
        }
        let scope = if !self.namespaced() {
            "Cluster-wide".into()
        } else if !namespace.is_empty() {
            args.push(format!("--namespace={namespace}"));
            format!("Namespace {namespace}")
        } else if matches!(action, Action::List) {
            args.push("--all-namespaces".into());
            "All namespaces".into()
        } else {
            "Each context's default namespace".into()
        };
        if matches!(action, Action::Yaml) {
            args.push("--output=yaml".into());
        }
        Ok(kubernetes::RunPlan::Custom {
            name: Some(match action {
                Action::List => format!("List {resource}"),
                Action::Describe => format!("Describe {resource}/{name}"),
                Action::Yaml => format!("YAML for {resource}/{name}"),
            }),
            args,
            scope,
        })
    }
}

#[derive(Clone, Copy)]
enum Action {
    List,
    Describe,
    Yaml,
}

pub(crate) struct Explorer {
    resource: Resource,
    namespace: Entity<InputState>,
    name: Entity<InputState>,
    error: Option<SharedString>,
}

impl Workspace {
    pub(crate) fn toggle_kubernetes_explorer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.kubernetes_explorer_open = !self.kubernetes_explorer_open;
        if self.kubernetes_explorer_open && self.kubernetes_explorer.is_none() {
            self.kubernetes_explorer = Some(Explorer {
                resource: Resource::default(),
                namespace: cx.new(|cx| InputState::new(window, cx).placeholder("Namespace")),
                name: cx.new(|cx| InputState::new(window, cx).placeholder("Resource name")),
                error: None,
            });
        }
        let focus = if self.kubernetes_explorer_open {
            self.kubernetes_explorer
                .as_ref()
                .map(|explorer| explorer.namespace.focus_handle(cx))
        } else {
            self.kubernetes_input
                .as_ref()
                .map(|input| input.focus_handle(cx))
        };
        if let Some(focus) = focus {
            window.on_next_frame(move |window, cx| focus.focus(window, cx));
        }
        cx.notify();
    }

    fn explore_resource(&mut self, action: Action, cx: &mut Context<Self>) {
        let targets = self.kubernetes_targets();
        let Some(explorer) = &mut self.kubernetes_explorer else {
            return;
        };
        let plan = explorer.resource.plan(
            &explorer.namespace.read(cx).value(),
            &explorer.name.read(cx).value(),
            action,
        );
        match plan {
            Ok(plan) => {
                explorer.error = None;
                self.run_kubernetes(plan, targets, cx);
            }
            Err(error) => {
                explorer.error = Some(error.to_string().into());
                cx.notify();
            }
        }
    }

    pub(crate) fn render_kubernetes_explorer(
        &self,
        can_run: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let explorer = self
            .kubernetes_explorer
            .as_ref()
            .filter(|_| self.kubernetes_explorer_open)?;
        let active = explorer.resource;
        let workspace = cx.entity().downgrade();
        let picker = Button::new("explorer-resource")
            .small()
            .label(active.key())
            .dropdown_menu(move |menu, _, _| {
                Resource::ALL.into_iter().fold(menu, |menu, resource| {
                    let view = workspace.clone();
                    menu.item(
                        PopupMenuItem::new(resource.key())
                            .checked(resource == active)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |workspace, cx| {
                                    if let Some(explorer) = &mut workspace.kubernetes_explorer {
                                        explorer.resource = resource;
                                        explorer.error = None;
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                })
            });
        let button = |label, action| {
            Button::new(label)
                .small()
                .ghost()
                .label(label)
                .disabled(!can_run)
                .on_click(
                    cx.listener(move |workspace, _, _, cx| workspace.explore_resource(action, cx)),
                )
        };
        Some(
            div()
                .flex_none()
                .border_b_1()
                .border_color(cx.theme().border)
                .px_2()
                .py_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(picker)
                        .when(active.namespaced(), |bar| {
                            bar.child(
                                div().w(px(130.)).child(
                                    Input::new(&explorer.namespace)
                                        .small()
                                        .aria_label("Resource namespace"),
                                ),
                            )
                        })
                        .child(button("List", Action::List))
                        .child(
                            div().w(px(150.)).child(
                                Input::new(&explorer.name)
                                    .small()
                                    .aria_label("Resource name"),
                            ),
                        )
                        .child(button("Describe", Action::Describe))
                        .child(button("YAML", Action::Yaml)),
                )
                .children(explorer.error.as_ref().map(|error| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                })),
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/resource_explorer.rs"]
mod tests;
