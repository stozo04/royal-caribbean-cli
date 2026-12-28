use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;
use ureq::{Agent, Body, http::Response};

use crate::error::{Error, Result};
use crate::network::{Diagnostics, Network};

pub const DIRECTORY: &str = "https://cruisemeter.com/lines/royal";
pub const CALENDARS: &str = "https://cruisemeter.com/ships/royal";
pub const MCP: &str = "https://api.cruisemeter.com/mcp";
const PROTOCOL: &str = "2025-06-18";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const USER_AGENT: &str = concat!(
    env!("CARGO_PKG_NAME"),
    "/",
    env!("CARGO_PKG_VERSION"),
    " (+",
    env!("CARGO_PKG_REPOSITORY"),
    ")"
);

#[derive(Debug, Clone, Copy)]
pub enum Tool {
    Sailing,
    Addons,
    FareHistory,
    FareDrops,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sailing => "get_sailing",
            Self::Addons => "get_sailing_add_ons",
            Self::FareHistory => "get_price_history",
            Self::FareDrops => "get_price_drops",
        }
    }
}

pub struct Client {
    http: Agent,
    next_id: u32,
    pub info: Diagnostics,
}

fn config(network: Network) -> (ureq::config::Config, Diagnostics) {
    let config = Agent::config_builder()
        .user_agent(USER_AGENT)
        .proxy(network.proxy)
        .tls_config(network.tls)
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    (config, network.info)
}

impl Client {
    pub fn new() -> Result<Self> {
        Ok(Self::with_network(Network::load()?))
    }

    pub fn with_network(network: Network) -> Self {
        let (config, info) = config(network);
        Self {
            http: config.into(),
            next_id: 1,
            info,
        }
    }

    pub fn directory(&self) -> Result<String> {
        self.page(DIRECTORY)
    }

    pub fn calendar(&self, code: &str) -> Result<String> {
        let url = calendar_url(code)?;
        self.page(&url)
    }

    fn page(&self, url: &str) -> Result<String> {
        let stage = if url == DIRECTORY {
            "directory"
        } else {
            "calendar"
        };
        let mut response = self.http.get(url).call().map_err(|e| transport(e, stage))?;
        status(response.status().as_u16(), stage)?;
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(|e| transport(e, stage))?;
        String::from_utf8(body).map_err(|_| Error::format().at(stage))
    }

    fn post(&self, stage: &'static str, message: Value) -> Result<Response<Body>> {
        let response = self
            .http
            .post(MCP)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .send_json(message)
            .map_err(|e| transport(e, stage))?;
        status(response.status().as_u16(), stage)?;
        Ok(response)
    }

    fn rpc(&mut self, stage: &'static str, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut response = self.post(
            stage,
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
        )?;
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_vec()
            .map_err(|e| transport(e, stage))?;
        let payload = serde_json::from_slice(&body).map_err(|_| Error::format().at(stage))?;
        rpc_result(payload, id).map_err(|e| e.at(stage))
    }

    /// CruiseMeter's anonymous endpoint is stateless and returns JSON responses.
    pub fn initialize(&mut self) -> Result<()> {
        let hello = self.rpc(
            "initialize",
            "initialize",
            json!({
                "protocolVersion": PROTOCOL, "capabilities": {},
                "clientInfo": {"name": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION")}
            }),
        )?;
        if hello["protocolVersion"] != PROTOCOL || !hello["capabilities"]["tools"].is_object() {
            return Err(Error::format().at("initialize"));
        }
        self.post(
            "notifications/initialized",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        )?;
        Ok(())
    }

    pub fn read<T: DeserializeOwned>(&mut self, tool: Tool, arguments: Value) -> Result<T> {
        if self.next_id == 1 {
            self.initialize()?;
        }
        let result = self.rpc(
            tool.name(),
            "tools/call",
            json!({"name":tool.name(), "arguments":arguments}),
        )?;
        decode(result).map_err(|e| e.at(tool.name()))
    }
}

pub fn calendar_url(code: &str) -> Result<String> {
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(Error::format());
    }
    Ok(format!("{CALENDARS}/{code}"))
}

fn transport(error: ureq::Error, stage: &'static str) -> Error {
    let err = match error {
        ureq::Error::BodyExceedsLimit(_) => Error::format(),
        ureq::Error::ConnectProxyFailed(reason) => {
            // ureq 3.6 provides no separate CONNECT status. Extract only the
            // numeric HTTP code from its own fixed format. Never display text.
            let mut err = Error::new(2, "proxy_connect",
                "Proxy CONNECT failed before the destination TLS handshake. Stop and check with the network operator.").at(stage);
            if let Some((code, repeated)) = reason
                .strip_prefix("proxy server responded ")
                .and_then(|s| s.split_once('/'))
                && code == repeated
                && code.len() == 3
                && let Ok(status @ 100..=599) = code.parse::<u16>()
            {
                err = err.status(status);
            }
            return err;
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::TlsRequired => tls_error(),
        ureq::Error::Io(ref io) if io.get_ref().is_some_and(|err| err.is::<rustls::Error>()) => {
            tls_error()
        }
        ureq::Error::Timeout(_) => Error::new(2, "timeout", "The HTTPS request timed out."),
        ureq::Error::HostNotFound => Error::new(
            2,
            "dns",
            "Could not resolve the configured destination or proxy.",
        ),
        _ => Error::network(),
    };
    err.at(stage)
}

fn tls_error() -> Error {
    Error::new(
        2,
        "tls",
        "TLS negotiation or certificate validation failed. Check trusted roots with the network operator. Keep verification enabled.",
    )
}

fn status(code: u16, stage: &'static str) -> Result<()> {
    let error = match code {
        200 | 202 => return Ok(()),
        429 => Error::new(
            2,
            "rate_limited",
            "CruiseMeter is rate limiting requests. Wait before checking again.",
        ),
        401 | 403 | 407 | 451 => Error::new(
            2,
            "access_denied",
            "Access was denied by the service or a network intermediary. Stop and confirm access with the operator or CruiseMeter.",
        ),
        300..=399 => {
            Error::source("Unexpected redirect from CruiseMeter. No redirect was followed.")
        }
        _ => Error::source("CruiseMeter did not complete the request. Try again later."),
    };
    Err(error.status(code).at(stage))
}

fn rpc_result(mut payload: Value, id: u32) -> Result<Value> {
    if payload["jsonrpc"] != "2.0" || payload["id"] != id {
        return Err(Error::format());
    }
    if payload.get("error").is_some() {
        return Err(Error::source(
            "CruiseMeter could not complete the query. Check the request and try later.",
        ));
    }
    payload
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(Error::format)
}

fn decode<T: DeserializeOwned>(mut result: Value) -> Result<T> {
    if result.get("isError").is_some_and(|flag| flag != false) {
        return Err(Error::source(
            "No result from CruiseMeter. Verify the public sailing ID, guest count and data availability.",
        ));
    }
    let data = result
        .get_mut("structuredContent")
        .ok_or_else(Error::format)?
        .take();
    serde_json::from_value(data).map_err(|_| Error::format())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_https_endpoints_only_no_redirect_or_insecure_tls() {
        let (policy, _) = config(Network::test_policy());
        assert!(policy.https_only());
        assert!(!policy.tls_config().disable_verification());
        assert_eq!(policy.max_redirects(), 0);
        assert_eq!(MCP, "https://api.cruisemeter.com/mcp");
        assert_eq!(DIRECTORY, "https://cruisemeter.com/lines/royal");
        assert_eq!(
            calendar_url("IC").unwrap(),
            "https://cruisemeter.com/ships/royal/IC"
        );
        for bad in [
            "//",
            "..",
            "IC?x",
            "IC#test",
            "http://example.net",
            "IC/../xx",
            "ic",
            "Ø",
        ] {
            assert!(calendar_url(bad).is_err());
        }
    }

    #[test]
    fn ignores_text_and_rejects_mismatched_responses() {
        assert!(rpc_result(json!({"jsonrpc":"2.0","id":8,"result":{}}), 1).is_err());
        assert!(
            rpc_result(
                json!({"jsonrpc":"2.0","id":1,"error":{"message":"secret"}}),
                1
            )
            .is_err()
        );
        let err =
            decode::<Value>(json!({"isError":true,"content":[{"text":"secret"}]})).unwrap_err();
        assert!(!err.message.contains("secret"));
        assert!(decode::<Value>(json!({"content":[{"text":"not a price"}]})).is_err());
        let ok: u32 = decode(json!({"structuredContent":4,"content":[{"text":"ignore"}]})).unwrap();
        assert_eq!(ok, 4);
    }
}
