use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::net::ToSocketAddrs;

use codex_config::McpServerConfig;
use codex_config::McpServerDisabledReason;
use codex_config::McpServerTransportConfig;
use url::Url;

pub(crate) fn apply_runtime_activation(servers: &mut HashMap<String, McpServerConfig>) {
    let interface_ips = servers
        .values()
        .any(|server| {
            server.enabled
                && server
                    .activation
                    .as_ref()
                    .is_some_and(|activation| !activation.local_subnets.is_empty())
        })
        .then(|| get_local_interface_ips().map_err(|err| err.to_string()));
    let interface_ips = interface_ips
        .as_ref()
        .map(|ips| ips.as_deref().map_err(std::string::String::as_str));
    apply_runtime_activation_with_environment(servers, interface_ips, resolve_host);
}

fn get_local_interface_ips() -> io::Result<Vec<IpAddr>> {
    if_addrs::get_if_addrs().map(|interfaces| interfaces.into_iter().map(|interface| interface.ip()).collect())
}

fn resolve_host(host: &str) -> Result<bool, String> {
    if host.parse::<IpAddr>().is_ok() {
        return Ok(true);
    }

    (host, 0)
        .to_socket_addrs()
        .map(|mut addresses| addresses.next().is_some())
        .map_err(|err| err.to_string())
}

fn set_activation_disabled(server: &mut McpServerConfig, reason: String) {
    server.enabled = false;
    server.disabled_reason = Some(McpServerDisabledReason::Activation { reason });
}

fn apply_runtime_activation_with_environment(
    servers: &mut HashMap<String, McpServerConfig>,
    interface_ips: Option<Result<&[IpAddr], &str>>,
    mut host_resolver: impl FnMut(&str) -> Result<bool, String>,
) {
    for server in servers.values_mut() {
        if !server.enabled {
            continue;
        }

        let Some(activation) = server.activation.clone() else {
            continue;
        };

        if !activation.local_subnets.is_empty() {
            match interface_ips {
                Some(Ok(interface_ips))
                    if activation.local_subnets.iter().any(|cidr| {
                        interface_ips
                            .iter()
                            .copied()
                            .any(|interface_ip| cidr.contains(interface_ip))
                    }) => {}
                Some(Ok(_)) => {
                    let subnets = activation
                        .local_subnets
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    set_activation_disabled(
                        server,
                        format!("no local interface matched any configured subnet: {subnets}"),
                    );
                    continue;
                }
                Some(Err(err)) => {
                    set_activation_disabled(
                        server,
                        format!("failed to enumerate local interfaces: {err}"),
                    );
                    continue;
                }
                None => {}
            }
        }

        if !activation.require_resolvable_host {
            continue;
        }

        let host_failure_reason = match server.transport.clone() {
            McpServerTransportConfig::Stdio { .. } => Some(
                "require_resolvable_host is only supported for streamable HTTP servers"
                    .to_string(),
            ),
            McpServerTransportConfig::StreamableHttp { url, .. } => match Url::parse(&url) {
                Err(err) => Some(format!("streamable HTTP URL could not be parsed: {err}")),
                Ok(parsed_url) => match parsed_url.host_str() {
                    None => Some(format!("streamable HTTP URL has no host: {url}")),
                    Some(host) if host.parse::<IpAddr>().is_ok() => None,
                    Some(host) => match host_resolver(host) {
                        Ok(true) => None,
                        Ok(false) => Some(format!("host {host} was not resolvable")),
                        Err(err) => Some(format!("host {host} was not resolvable: {err}")),
                    },
                },
            },
        };

        if let Some(reason) = host_failure_reason {
            set_activation_disabled(server, reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::apply_runtime_activation_with_environment;
    use codex_config::IpCidr;
    use codex_config::McpServerActivationConfig;
    use codex_config::McpServerConfig;
    use codex_config::McpServerDisabledReason;
    use codex_config::McpServerTransportConfig;
    use pretty_assertions::assert_eq;
    use std::collections::HashMap;
    use std::net::IpAddr;
    use std::str::FromStr;

    fn activated_stdio_server() -> McpServerConfig {
        McpServerConfig {
            transport: McpServerTransportConfig::Stdio {
                command: "echo".to_string(),
                args: Vec::new(),
                env: None,
                env_vars: Vec::new(),
                cwd: None,
            },
            activation: Some(McpServerActivationConfig {
                local_subnets: vec![IpCidr::from_str("10.1.0.0/16").expect("valid CIDR")],
                require_resolvable_host: false,
            }),
            experimental_environment: None,
            enabled: true,
            required: false,
            supports_parallel_tool_calls: false,
            disabled_reason: None,
            startup_timeout_sec: None,
            tool_timeout_sec: None,
            default_tools_approval_mode: None,
            enabled_tools: None,
            disabled_tools: None,
            scopes: None,
            oauth_resource: None,
            tools: HashMap::new(),
        }
    }

    fn activated_http_server() -> McpServerConfig {
        McpServerConfig {
            transport: McpServerTransportConfig::StreamableHttp {
                url: "https://clearpass.example/mcp".to_string(),
                bearer_token_env_var: None,
                http_headers: None,
                env_http_headers: None,
            },
            activation: Some(McpServerActivationConfig {
                local_subnets: Vec::new(),
                require_resolvable_host: true,
            }),
            experimental_environment: None,
            enabled: true,
            required: false,
            supports_parallel_tool_calls: false,
            disabled_reason: None,
            startup_timeout_sec: None,
            tool_timeout_sec: None,
            default_tools_approval_mode: None,
            enabled_tools: None,
            disabled_tools: None,
            scopes: None,
            oauth_resource: None,
            tools: HashMap::new(),
        }
    }

    #[test]
    fn runtime_activation_disables_servers_when_no_local_ip_matches() {
        let mut servers = HashMap::from([("vpn".to_string(), activated_stdio_server())]);

        apply_runtime_activation_with_environment(
            &mut servers,
            Some(Ok(&[IpAddr::from([192, 168, 1, 10])])),
            |_| panic!("subnet-only activation should not resolve hosts"),
        );

        assert_eq!(
            servers
                .get("vpn")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((
                false,
                Some(McpServerDisabledReason::Activation {
                    reason: "no local interface matched any configured subnet: 10.1.0.0/16"
                        .to_string(),
                }),
            ))
        );
    }

    #[test]
    fn runtime_activation_keeps_servers_enabled_when_local_ip_matches() {
        let mut servers = HashMap::from([("vpn".to_string(), activated_stdio_server())]);

        apply_runtime_activation_with_environment(
            &mut servers,
            Some(Ok(&[IpAddr::from([10, 1, 2, 3])])),
            |_| panic!("subnet-only activation should not resolve hosts"),
        );

        assert_eq!(
            servers
                .get("vpn")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((true, None))
        );
    }

    #[test]
    fn runtime_activation_disables_servers_when_interface_lookup_fails() {
        let mut servers = HashMap::from([("vpn".to_string(), activated_stdio_server())]);

        apply_runtime_activation_with_environment(
            &mut servers,
            Some(Err("boom")),
            |_| panic!("subnet-only activation should not resolve hosts"),
        );

        assert_eq!(
            servers
                .get("vpn")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((
                false,
                Some(McpServerDisabledReason::Activation {
                    reason: "failed to enumerate local interfaces: boom".to_string(),
                }),
            ))
        );
    }

    #[test]
    fn runtime_activation_disables_servers_when_host_is_not_resolvable() {
        let mut servers = HashMap::from([("clearpass".to_string(), activated_http_server())]);

        apply_runtime_activation_with_environment(&mut servers, None, |_| Err("dns failure".to_string()));

        assert_eq!(
            servers
                .get("clearpass")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((
                false,
                Some(McpServerDisabledReason::Activation {
                    reason: "host clearpass.example was not resolvable: dns failure".to_string(),
                }),
            ))
        );
    }

    #[test]
    fn runtime_activation_keeps_servers_enabled_when_host_is_resolvable() {
        let mut servers = HashMap::from([("clearpass".to_string(), activated_http_server())]);

        apply_runtime_activation_with_environment(&mut servers, None, |_| Ok(true));

        assert_eq!(
            servers
                .get("clearpass")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((true, None))
        );
    }

    #[test]
    fn runtime_activation_treats_ip_literal_hosts_as_resolvable() {
        let mut server = activated_http_server();
        server.transport = McpServerTransportConfig::StreamableHttp {
            url: "https://203.0.113.10/mcp".to_string(),
            bearer_token_env_var: None,
            http_headers: None,
            env_http_headers: None,
        };
        let mut servers = HashMap::from([("clearpass".to_string(), server)]);

        apply_runtime_activation_with_environment(&mut servers, None, |_| Ok(false));

        assert_eq!(
            servers
                .get("clearpass")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((true, None))
        );
    }

    #[test]
    fn runtime_activation_disables_stdio_servers_when_resolvable_host_is_required() {
        let mut server = activated_stdio_server();
        server.activation = Some(McpServerActivationConfig {
            local_subnets: Vec::new(),
            require_resolvable_host: true,
        });
        let mut servers = HashMap::from([("clearpass".to_string(), server)]);

        apply_runtime_activation_with_environment(&mut servers, None, |_| Ok(true));

        assert_eq!(
            servers
                .get("clearpass")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((
                false,
                Some(McpServerDisabledReason::Activation {
                    reason: "require_resolvable_host is only supported for streamable HTTP servers"
                        .to_string(),
                }),
            ))
        );
    }

    #[test]
    fn runtime_activation_requires_both_subnet_and_resolvable_host_checks_to_pass() {
        let mut server = activated_http_server();
        server.activation = Some(McpServerActivationConfig {
            local_subnets: vec![IpCidr::from_str("10.1.0.0/16").expect("valid CIDR")],
            require_resolvable_host: true,
        });
        let mut servers = HashMap::from([("clearpass".to_string(), server)]);

        apply_runtime_activation_with_environment(
            &mut servers,
            Some(Ok(&[IpAddr::from([10, 1, 2, 3])])),
            |_| Ok(false),
        );

        assert_eq!(
            servers
                .get("clearpass")
                .map(|server| (server.enabled, server.disabled_reason.clone())),
            Some((
                false,
                Some(McpServerDisabledReason::Activation {
                    reason: "host clearpass.example was not resolvable".to_string(),
                }),
            ))
        );
    }
}
