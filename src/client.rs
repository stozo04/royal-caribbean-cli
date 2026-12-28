use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;
use ureq::{Agent, Body, http::Response};

use crate::error::{Error, Result};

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
}

fn config() -> ureq::config::Config {
    Agent::config_builder()
        .user_agent(USER_AGENT)
        .proxy(None)
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
}

impl Client {
    pub fn new() -> Self {
        Self {
            http: config().into(),
            next_id: 1,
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
        let mut response = self.http.get(url).call().map_err(|_| Error::network())?;
        status(&response)?;
        response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_to_string()
            .map_err(|_| Error::format())
    }

    fn post(&self, message: Value) -> Result<Response<Body>> {
        let response = self
            .http
            .post(MCP)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .send_json(message)
            .map_err(|_| Error::network())?;
        status(&response)?;
        Ok(response)
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut response =
            self.post(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let payload = response
            .body_mut()
            .with_config()
            .limit(MAX_BYTES)
            .read_json()
            .map_err(|_| Error::format())?;
        rpc_result(payload, id)
    }

    /// CruiseMeter's anonymous endpoint is stateless and returns JSON responses.
    pub fn read<T: DeserializeOwned>(&mut self, tool: Tool, arguments: Value) -> Result<T> {
        if self.next_id == 1 {
            let hello = self.rpc("initialize", json!({
                "protocolVersion": PROTOCOL, "capabilities": {},
                "clientInfo": {"name": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION")}
            }))?;
            if hello["protocolVersion"] != PROTOCOL || !hello["capabilities"]["tools"].is_object() {
                return Err(Error::format());
            }
            self.post(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        }
        let result = self.rpc(
            "tools/call",
            json!({"name":tool.name(), "arguments":arguments}),
        )?;
        decode(result)
    }
}

pub fn calendar_url(code: &str) -> Result<String> {
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(Error::format());
    }
    Ok(format!("{CALENDARS}/{code}"))
}

fn status(response: &Response<Body>) -> Result<()> {
    match response.status().as_u16() {
        200 | 202 => Ok(()),
        429 => Err(Error::new(
            2,
            "rate_limited",
            "CruiseMeter is rate limiting requests. Wait before checking again.",
        )),
        401 | 403 => Err(Error::source(
            "CruiseMeter declined the public request. No login is needed. Try later.",
        )),
        300..=399 => Err(Error::source(
            "Unexpected redirect from CruiseMeter. No redirect was followed.",
        )),
        _ => Err(Error::source(
            "CruiseMeter did not complete the request. Try again later.",
        )),
    }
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
    fn fixed_endpoints_only_no_redirect_or_proxy() {
        let policy = config();
        assert!(policy.https_only());
        assert!(policy.proxy().is_none());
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
