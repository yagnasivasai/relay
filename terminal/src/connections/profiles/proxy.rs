//! Persisted outbound proxy settings and address validation.

use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyProfile {
    pub kind: ProxyType,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password_env: Option<String>,
}

impl ProxyProfile {
    pub fn address(&self) -> String {
        let scheme = match self.kind {
            ProxyType::HttpConnect => "http",
            ProxyType::Socks5 => "socks5",
        };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!("{scheme}://{host}:{}", self.port)
    }

    pub fn parse_address(value: &str) -> gpui_kit::Result<Option<Self>> {
        if value.is_empty() {
            return Ok(None);
        }
        let bad = || std::io::Error::other("Enter http://host:port or socks5://host:port");
        let (scheme, address) = value.split_once("://").ok_or_else(bad)?;
        let kind = match scheme {
            "http" => ProxyType::HttpConnect,
            "socks5" => ProxyType::Socks5,
            _ => return Err(bad().into()),
        };
        let (host, port) = address.rsplit_once(':').ok_or_else(bad)?;
        let host = if let Some(inner) = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
        {
            inner.parse::<std::net::Ipv6Addr>().map_err(|_| bad())?;
            inner
        } else {
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
            {
                return Err(bad().into());
            }
            host
        };
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(bad)?;
        Ok(Some(Self {
            kind,
            host: host.to_owned(),
            port,
            username: None,
            password_env: None,
        }))
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyType {
    HttpConnect,
    Socks5,
}
