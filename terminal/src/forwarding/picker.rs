//! Kubernetes discovery for the forwarding form.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Context,
    Namespace,
    Service,
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    executable: String,
    kubeconfig: Option<String>,
    context: String,
    namespace: Option<String>,
}

#[derive(Clone)]
struct Resource {
    name: String,
    ports: Vec<u16>,
}

#[derive(Default)]
struct Choices {
    scope: Option<Scope>,
    task: Option<Task<()>>,
    result: Option<anyhow::Result<Vec<Resource>>>,
}

#[derive(Default)]
pub(super) struct Picker {
    namespaces: Choices,
    services: Choices,
}

impl Picker {
    fn choices(&mut self, services: bool) -> &mut Choices {
        if services {
            &mut self.services
        } else {
            &mut self.namespaces
        }
    }
}

fn discover(scope: &Scope) -> anyhow::Result<Vec<Resource>> {
    let mut command = kubernetes::command(&scope.executable, scope.kubeconfig.as_deref());
    command
        .arg(format!("--context={}", scope.context))
        .arg("--request-timeout=10s");
    let resource = if let Some(namespace) = &scope.namespace {
        command.arg(format!("--namespace={namespace}"));
        "services"
    } else {
        "namespaces"
    };
    command.args(["get", resource, "-o", "json"]);
    let (success, output, stderr) =
        kubernetes::capture(&mut command, Duration::from_secs(15), || false)?;
    if !success {
        let detail: String = String::from_utf8_lossy(&stderr)
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect();
        anyhow::bail!("Could not list {resource}. {detail}");
    }
    parse_resources(&output)
}

fn parse_resources(output: &[u8]) -> anyhow::Result<Vec<Resource>> {
    let response: serde_json::Value = serde_json::from_slice(output)?;
    let items = response["items"]
        .as_array()
        .context("Missing resource list")?;
    let mut resources = items
        .iter()
        .filter_map(|item| {
            let name = item["metadata"]["name"]
                .as_str()
                .filter(|name| valid_name(name))?;
            let mut ports = Vec::new();
            if let Some(entries) = item["spec"]["ports"].as_array() {
                for entry in entries {
                    if entry
                        .get("protocol")
                        .is_none_or(|protocol| protocol == "TCP")
                        && let Some(port) = entry["port"]
                            .as_u64()
                            .and_then(|port| u16::try_from(port).ok())
                        && port != 0
                        && !ports.contains(&port)
                    {
                        ports.push(port);
                    }
                }
            }
            Some(Resource {
                name: name.to_owned(),
                ports,
            })
        })
        .collect::<Vec<_>>();
    resources.sort_by(|left, right| left.name.cmp(&right.name));
    resources.dedup_by(|left, right| left.name == right.name);
    Ok(resources)
}

impl Workspace {
    fn forward_scope(&self, manager: &Manager, services: bool, cx: &App) -> Option<Scope> {
        let context = manager.context.read(cx).value();
        let context = context.trim();
        if context.is_empty() {
            return None;
        }
        let namespace = manager.namespace.read(cx).value();
        let namespace = namespace.trim();
        Some(Scope {
            executable: self.kubectl_executable.clone(),
            kubeconfig: self.kubeconfig.clone(),
            context: context.into(),
            namespace: services.then(|| {
                if namespace.is_empty() {
                    "default"
                } else {
                    namespace
                }
                .into()
            }),
        })
    }

    fn load_forward_choices(&mut self, services: bool, cx: &mut Context<Self>) {
        let Some(scope) = self
            .kube_forwards
            .as_ref()
            .and_then(|m| self.forward_scope(m, services, cx))
        else {
            return;
        };
        let lookup = scope.clone();
        let job = cx
            .background_executor()
            .spawn(async move { discover(&lookup) });
        let request = scope.clone();
        let task = cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(manager) = &mut view.kube_forwards {
                    let choices = manager.picker.choices(services);
                    if choices.scope.as_ref() == Some(&request) {
                        choices.result = Some(result);
                        choices.task = None;
                        cx.notify();
                    }
                }
            });
        });
        *self
            .kube_forwards
            .as_mut()
            .unwrap()
            .picker
            .choices(services) = Choices {
            scope: Some(scope),
            task: Some(task),
            result: None,
        };
        cx.notify();
    }

    pub(super) fn forward_kubernetes_picker(
        &self,
        manager: &Manager,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 3] {
        let contexts = match &self.kubernetes_contexts {
            Some(Ok(list)) => Ok(list.as_slice()),
            Some(Err(error)) => Err(error.to_string()),
            None => Err(if self.kubernetes_load.is_some() {
                "Loading contexts…".into()
            } else {
                "Refresh contexts or enter one manually".into()
            }),
        };
        let choices = |services: bool, choices: &Choices| {
            if choices.scope.is_some() && choices.scope == self.forward_scope(manager, services, cx)
            {
                match &choices.result {
                    Some(Ok(names)) => {
                        return Ok(names.iter().map(|resource| resource.name.clone()).collect());
                    }
                    Some(Err(error)) => return Err(error.to_string()),
                    None => return Err("Loading…".into()),
                }
            }
            Err("Refresh choices or enter a value manually".into())
        };
        let namespaces = choices(false, &manager.picker.namespaces);
        let services = choices(true, &manager.picker.services);
        let workspace = cx.entity().downgrade();
        let dropdown = |id,
                        label: &'static str,
                        values: Result<Vec<String>, String>,
                        field: Field| {
            let workspace = workspace.clone();
            Button::new(id)
                .small()
                .outline()
                .label(label)
                .icon(Icon::new(IconName::ChevronDown))
                .dropdown_menu(move |mut menu, _, _| {
                    match &values {
                        Ok(names) if !names.is_empty() => {
                            for name in names {
                                let name = name.clone();
                                let workspace = workspace.clone();
                                menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                    move |_, window, cx| {
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            workspace
                                                .choose_forward_resource(field, &name, window, cx);
                                        });
                                    },
                                ));
                            }
                        }
                        Ok(_) => menu = menu.item(PopupMenuItem::new("No matches").disabled(true)),
                        Err(message) => {
                            menu = menu.item(PopupMenuItem::new(message.clone()).disabled(true))
                        }
                    }
                    let workspace = workspace.clone();
                    menu.separator()
                        .item(PopupMenuItem::new("Refresh").on_click(move |_, _, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                if field == Field::Context {
                                    workspace.load_kubernetes_contexts(cx);
                                } else {
                                    workspace.load_forward_choices(field == Field::Service, cx);
                                }
                            });
                        }))
                        .scrollable(true)
                })
        };
        [
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(dropdown(
                    "forward-context-menu",
                    "Context",
                    contexts.map(<[String]>::to_vec),
                    Field::Context,
                ))
                .child(
                    div()
                        .w(FIELD_WIDTH)
                        .child(Input::new(&manager.context).aria_label("Kubernetes context")),
                )
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(dropdown(
                    "forward-namespace-menu",
                    "Namespace",
                    namespaces,
                    Field::Namespace,
                ))
                .child(
                    div()
                        .w(FIELD_WIDTH)
                        .child(Input::new(&manager.namespace).aria_label("Namespace")),
                )
                .into_any_element(),
            dropdown("forward-service-menu", "Service", services, Field::Service)
                .into_any_element(),
        ]
    }

    fn forward_service_ports<'a>(&self, manager: &'a Manager, name: &str, cx: &App) -> &'a [u16] {
        let choices = &manager.picker.services;
        if choices.scope.is_none() || choices.scope != self.forward_scope(manager, true, cx) {
            return &[];
        }
        choices
            .result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|resources| resources.iter().find(|resource| resource.name == name))
            .map_or(&[], |resource| resource.ports.as_slice())
    }

    pub(super) fn forward_destination_port(&self, manager: &Manager, cx: &App) -> AnyElement {
        let input = div()
            .w(FIELD_WIDTH)
            .child(Input::new(&manager.remote).aria_label("Destination port"));
        let destination = manager.destination.read(cx).value();
        let ports = destination
            .trim()
            .strip_prefix("service/")
            .filter(|_| manager.kubernetes)
            .map_or(&[][..], |name| {
                self.forward_service_ports(manager, name, cx)
            });
        if ports.len() < 2 {
            return input.into_any_element();
        }
        let remote = manager.remote.clone();
        let selected = remote.read(cx).value();
        let ports = ports.to_vec();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(input)
            .child(
                Button::new("forward-service-port")
                    .small()
                    .outline()
                    .label("Service ports")
                    .icon(Icon::new(IconName::ChevronDown))
                    .dropdown_menu(move |mut menu, _, _| {
                        for port in &ports {
                            let port = port.to_string();
                            let remote = remote.clone();
                            menu = menu.item(
                                PopupMenuItem::new(port.clone())
                                    .checked(selected.as_str() == port)
                                    .on_click(move |_, window, cx| {
                                        remote.update(cx, |input, cx| {
                                            input.set_value(port.clone(), window, cx)
                                        });
                                        cx.refresh_windows();
                                    }),
                            );
                        }
                        menu.scrollable(true)
                    }),
            )
            .into_any_element()
    }

    fn choose_forward_resource(
        &mut self,
        field: Field,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let port = self
            .kube_forwards
            .as_ref()
            .filter(|_| field == Field::Service)
            .and_then(|manager| {
                self.forward_service_ports(manager, name, cx)
                    .first()
                    .copied()
            });
        let Some(manager) = &mut self.kube_forwards else {
            return;
        };
        if field == Field::Context && manager.context.read(cx).value().trim() != name {
            manager
                .context
                .update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
            manager
                .namespace
                .update(cx, |input, cx| input.set_value("", window, cx));
            manager
                .destination
                .update(cx, |input, cx| input.set_value("", window, cx));
        } else if field == Field::Namespace && manager.namespace.read(cx).value().trim() != name {
            manager
                .namespace
                .update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
            manager
                .destination
                .update(cx, |input, cx| input.set_value("", window, cx));
        } else if field == Field::Service {
            manager.remote.update(cx, |input, cx| {
                input.set_value(
                    port.map(|port| port.to_string()).unwrap_or_default(),
                    window,
                    cx,
                );
            });
            manager.destination.update(cx, |input, cx| {
                input.set_value(format!("service/{name}"), window, cx)
            });
        }
        manager.error = None;
        if field == Field::Context {
            self.load_forward_choices(false, cx);
        }
        if field != Field::Service {
            self.load_forward_choices(true, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/forward_picker.rs"]
mod tests;
