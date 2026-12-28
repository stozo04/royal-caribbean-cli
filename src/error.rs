use serde::Serialize;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize)]
pub struct Error {
    pub code: u8,
    pub kind: &'static str,
    pub message: &'static str,
}

impl Error {
    pub const fn new(code: u8, kind: &'static str, message: &'static str) -> Self {
        Self {
            code,
            kind,
            message,
        }
    }

    pub const fn usage(message: &'static str) -> Self {
        Self::new(64, "usage", message)
    }

    pub const fn state(message: &'static str) -> Self {
        Self::new(78, "state", message)
    }

    pub const fn source(message: &'static str) -> Self {
        Self::new(2, "source", message)
    }

    pub const fn format() -> Self {
        Self::new(
            2,
            "source_format",
            "CruiseMeter returned an unexpected response. Check the sailing page or update the CLI.",
        )
    }

    pub const fn network() -> Self {
        Self::new(
            2,
            "network",
            "Could not reach CruiseMeter over HTTPS. Check connectivity and try again later.",
        )
    }
}
