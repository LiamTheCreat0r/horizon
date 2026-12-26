//! HTTPS requests. An error names the service, never the URL or what was sent: both can hold a
//! token.

use crate::i18n::trf;
use serde_json::Value;
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

pub enum Body<'a> {
    None,
    Form(&'a [(&'a str, &'a str)]),
    Json(Value),
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .max_idle_connections_per_host(16)
            .user_agent(concat!("horizon-mobile/", env!("CARGO_PKG_VERSION")))
            .build()
    })
}

/// The error for a service that gave no answer, or broke off.
pub fn unreachable(service: &str) -> String {
    trf(
        "Could not reach {service}. Check your internet connection.",
        &[("service", service)],
    )
}

/// The status and JSON body of a request (null when the body isn't JSON). Err: no answer.
pub fn json(
    method: &str,
    url: &str,
    bearer: Option<&str>,
    body: Body,
    service: &str,
) -> Result<(u16, Value), String> {
    let mut request = agent()
        .request(method, url)
        .timeout(Duration::from_secs(20))
        .set("Accept", "application/json");
    if let Some(token) = bearer {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let sent = match body {
        Body::None => request.call(),
        Body::Form(fields) => request.send_form(fields),
        Body::Json(value) => request.send_json(value),
    };
    let response = match sent {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(_)) => return Err(unreachable(service)),
    };
    let status = response.status();
    let value = response.into_json().unwrap_or(Value::Null);
    Ok((status, value))
}

/// Opens a download.
pub fn open(url: &str, service: &str) -> Result<impl Read, String> {
    match agent().get(url).call() {
        Ok(response) => Ok(response.into_reader()),
        Err(ureq::Error::Status(status, _)) => Err(trf(
            "{service} refused a download (error {code}).",
            &[("service", service), ("code", &status.to_string())],
        )),
        Err(ureq::Error::Transport(_)) => Err(unreachable(service)),
    }
}
