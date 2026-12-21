use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub color_scheme: Option<PathBuf>,
    #[serde(default = "default_history")]
    pub scrollback: u32,
    pub transport: Transport,
}

fn default_history() -> u32 {
    5_000
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
#[allow(
    clippy::large_enum_variant,
    reason = "Keep SSH profiles inline to avoid an extra allocation per profile"
)]
pub enum Transport {
    Local {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Ssh(SshProfile),
    Serial {
        port: String,
        baud_rate: u32,
    },
    Telnet {
        host: String,
        #[serde(default = "telnet_port")]
        port: u16,
    },
}

fn telnet_port() -> u16 {
    23
}
mod proxy;
mod ssh;

pub use proxy::ProxyProfile;
pub use ssh::{JumpLogin, SshProfile};

#[derive(Clone)]
pub struct Profiles {
    pub default_profile: String,
    pub profiles: Vec<Profile>,
}

impl Default for Profiles {
    fn default() -> Self {
        let id = String::from("cmd");
        Self {
            default_profile: id.clone(),
            profiles: vec![Profile {
                id,
                name: "cmd".into(),
                cwd: None,
                env: HashMap::new(),
                color_scheme: None,
                scrollback: default_history(),
                transport: Transport::Local {
                    command: std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()),
                    args: vec!["/d".into()],
                },
            }],
        }
    }
}

impl Profiles {
    pub fn default_profile(&self) -> &Profile {
        self.profiles
            .iter()
            .find(|profile| profile.id == self.default_profile)
            .expect("the default profile was validated")
    }
}

impl Profile {
    pub fn resolve_route<'a>(&mut self, registry: impl Clone + Iterator<Item = &'a Profile>) {
        let Transport::Ssh(ssh) = &mut self.transport else {
            return;
        };
        fn visit<'a>(
            id: &str,
            registry: impl Clone + Iterator<Item = &'a Profile>,
            visited: &mut std::collections::HashSet<String>,
            ordered: &mut Vec<(String, SshProfile)>,
            outer_socket_override: bool,
        ) -> Result<(), String> {
            if visited.len() > 8 || !visited.insert(id.to_owned()) {
                return Err(format!("Repeated or excessive SSH jump profile '{id}'"));
            }
            let profile = registry
                .clone()
                .find(|candidate| candidate.id == id)
                .ok_or_else(|| format!("Unknown SSH jump profile '{id}'"))?;
            let Transport::Ssh(mut hop) = profile.transport.clone() else {
                return Err(format!("Jump profile '{id}' must use SSH"));
            };
            let nested = std::mem::take(&mut hop.jump_hosts);
            let socket_override = hop.outbound_proxy.is_some() || hop.proxy_command.is_some();
            if socket_override
                && (outer_socket_override
                    || !ordered.is_empty()
                    || !nested.is_empty()
                    || hop.jump_login.is_some())
            {
                return Err(format!(
                    "Jump profile '{id}' specifies a proxy after the initial connection"
                ));
            }
            for ancestor in nested {
                visit(
                    &ancestor,
                    registry.clone(),
                    visited,
                    ordered,
                    outer_socket_override,
                )?;
            }
            if let Some(jump) = hop.jump_login.take() {
                if visited.len() > 8 {
                    return Err(format!("Excessive SSH jumps in profile '{id}'"));
                }
                visited.insert(JumpLogin::route_id(id));
                ordered.push((JumpLogin::route_id(id), jump.ssh()));
            }
            hop.route = None;
            ordered.push((id.to_owned(), hop));
            Ok(())
        }
        let mut visited = std::collections::HashSet::from([self.id.clone()]);
        let mut ordered = Vec::new();
        let outer_socket_override = ssh.outbound_proxy.is_some() || ssh.proxy_command.is_some();
        ssh.route = Some(
            ssh.jump_hosts
                .iter()
                .try_for_each(|id| {
                    visit(
                        id,
                        registry.clone(),
                        &mut visited,
                        &mut ordered,
                        outer_socket_override,
                    )
                })
                .map(|()| {
                    if let Some(jump) = &ssh.jump_login {
                        ordered.push((JumpLogin::route_id(&self.id), jump.ssh()));
                    }
                    ordered
                }),
        );
    }

    pub fn palette(&self) -> gpui_kit::Result<crate::terminal_core::Palette> {
        let Some(path) = &self.color_scheme else {
            return Ok(crate::appearance::TerminalTheme::default().palette());
        };
        let source = std::fs::read_to_string(path)?;
        let scheme: ColorScheme = match path.extension().and_then(|extension| extension.to_str()) {
            Some("yaml" | "yml") => serde_saphyr::from_str(&source)?,
            _ => serde_json::from_str(&source)?,
        };
        let mut palette = crate::terminal_core::Palette {
            foreground: Some(parse_color(&scheme.foreground)?),
            background: Some(parse_color(&scheme.background)?),
            cursor: scheme.cursor.as_deref().map(parse_color).transpose()?,
            ..Default::default()
        };
        for (target, value) in palette.ansi.iter_mut().zip(&scheme.colors) {
            *target = Some(parse_color(value)?);
        }
        Ok(palette)
    }

    pub fn command(&self) -> gpui_kit::Result<(String, Vec<String>)> {
        match &self.transport {
            Transport::Local { command, args } if !command.trim().is_empty() => {
                Ok((command.clone(), args.clone()))
            }
            _ => Err(
                std::io::Error::other(format!("Invalid transport in profile {}", self.id)).into(),
            ),
        }
    }
}

#[derive(Deserialize)]
struct ColorScheme {
    foreground: String,
    background: String,
    cursor: Option<String>,
    colors: [String; 16],
}

fn parse_color(text: &str) -> gpui_kit::Result<u32> {
    let Some(hex) = text
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
    else {
        return Err(std::io::Error::other(format!("Expected a #RRGGBB color, got {text}")).into());
    };
    Ok(u32::from_str_radix(hex, 16)?)
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/profiles.rs"]
mod tests;
