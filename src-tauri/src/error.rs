use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical error codes returned across the Tauri IPC boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LockerErrorCode {
    AuthRequired,
    Network,
    CanvasForbidden,
    VaultIo,
    Db,
    InvalidInput,
    Cancelled,
    Internal,
}

/// Wire-format error payload serialized to the React frontend on IPC failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockerErrorPayload {
    pub code: LockerErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

/// Unified backend error type across all Locker Rust subsystems.
#[derive(Debug, Error)]
pub enum LockerError {
    #[error("{message}")]
    AuthRequired {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    Network {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    CanvasForbidden {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    VaultIo {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    Db {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    InvalidInput {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    Cancelled {
        message: String,
        details: Option<String>,
    },
    #[error("{message}")]
    Internal {
        message: String,
        details: Option<String>,
    },
}

pub type LockerResult<T> = Result<T, LockerError>;

impl LockerError {
    pub fn auth_required(message: impl Into<String>) -> Self {
        Self::AuthRequired {
            message: message.into(),
            details: None,
        }
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::Network {
            message: message.into(),
            details: None,
        }
    }

    pub fn canvas_forbidden(message: impl Into<String>) -> Self {
        Self::CanvasForbidden {
            message: message.into(),
            details: None,
        }
    }

    pub fn vault_io(message: impl Into<String>) -> Self {
        Self::VaultIo {
            message: message.into(),
            details: None,
        }
    }

    pub fn db(message: impl Into<String>) -> Self {
        Self::Db {
            message: message.into(),
            details: None,
        }
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::InvalidInput {
            message: message.into(),
            details: None,
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::Cancelled {
            message: message.into(),
            details: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal {
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, extra: impl Into<String>) -> Self {
        let extra = Some(extra.into());
        match &mut self {
            Self::AuthRequired { details, .. }
            | Self::Network { details, .. }
            | Self::CanvasForbidden { details, .. }
            | Self::VaultIo { details, .. }
            | Self::Db { details, .. }
            | Self::InvalidInput { details, .. }
            | Self::Cancelled { details, .. }
            | Self::Internal { details, .. } => *details = extra,
        }
        self
    }

    pub fn code(&self) -> LockerErrorCode {
        match self {
            Self::AuthRequired { .. } => LockerErrorCode::AuthRequired,
            Self::Network { .. } => LockerErrorCode::Network,
            Self::CanvasForbidden { .. } => LockerErrorCode::CanvasForbidden,
            Self::VaultIo { .. } => LockerErrorCode::VaultIo,
            Self::Db { .. } => LockerErrorCode::Db,
            Self::InvalidInput { .. } => LockerErrorCode::InvalidInput,
            Self::Cancelled { .. } => LockerErrorCode::Cancelled,
            Self::Internal { .. } => LockerErrorCode::Internal,
        }
    }

    pub fn details(&self) -> Option<&str> {
        match self {
            Self::AuthRequired { details, .. }
            | Self::Network { details, .. }
            | Self::CanvasForbidden { details, .. }
            | Self::VaultIo { details, .. }
            | Self::Db { details, .. }
            | Self::InvalidInput { details, .. }
            | Self::Cancelled { details, .. }
            | Self::Internal { details, .. } => details.as_deref(),
        }
    }

    pub fn display_with_details(&self) -> String {
        let (message, details) = match self {
            Self::AuthRequired { message, details }
            | Self::Network { message, details }
            | Self::CanvasForbidden { message, details }
            | Self::VaultIo { message, details }
            | Self::Db { message, details }
            | Self::InvalidInput { message, details }
            | Self::Cancelled { message, details }
            | Self::Internal { message, details } => (message, details.as_deref()),
        };

        match details.map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) if !message.contains(d) => format!("{message} ({d})"),
            _ => message.clone(),
        }
    }

    pub fn to_payload(&self) -> LockerErrorPayload {
        match self {
            Self::AuthRequired { message, details }
            | Self::Network { message, details }
            | Self::CanvasForbidden { message, details }
            | Self::VaultIo { message, details }
            | Self::Db { message, details }
            | Self::InvalidInput { message, details }
            | Self::Cancelled { message, details }
            | Self::Internal { message, details } => LockerErrorPayload {
                code: self.code(),
                message: message.clone(),
                details: details.clone(),
            },
        }
    }
}

impl From<LockerError> for LockerErrorPayload {
    fn from(err: LockerError) -> Self {
        err.to_payload()
    }
}

impl Serialize for LockerError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_payload().serialize(serializer)
    }
}

impl From<std::io::Error> for LockerError {
    fn from(err: std::io::Error) -> Self {
        Self::vault_io("Vault filesystem operation failed").with_details(err.to_string())
    }
}

impl From<rusqlite::Error> for LockerError {
    fn from(err: rusqlite::Error) -> Self {
        Self::db("SQLite database error").with_details(err.to_string())
    }
}

impl From<r2d2::Error> for LockerError {
    fn from(err: r2d2::Error) -> Self {
        Self::db("Database connection pool error").with_details(err.to_string())
    }
}

impl From<reqwest::Error> for LockerError {
    fn from(err: reqwest::Error) -> Self {
        Self::network("HTTP request failed").with_details(err.to_string())
    }
}

impl From<serde_json::Error> for LockerError {
    fn from(err: serde_json::Error) -> Self {
        Self::internal("JSON serialization error").with_details(err.to_string())
    }
}

impl From<url::ParseError> for LockerError {
    fn from(err: url::ParseError) -> Self {
        Self::invalid_input("Invalid URL").with_details(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_with_details_formats_all_cases_cleanly() {
        let with_details = LockerError::vault_io("Vault filesystem operation failed")
            .with_details("Too many open files (os error 24)");
        assert_eq!(
            with_details.details(),
            Some("Too many open files (os error 24)")
        );
        assert_eq!(
            with_details.to_string(),
            "Vault filesystem operation failed"
        );
        assert_eq!(
            with_details.display_with_details(),
            "Vault filesystem operation failed (Too many open files (os error 24))"
        );

        let without_details = LockerError::network("Canvas request failed");
        assert_eq!(without_details.details(), None);
        assert_eq!(
            without_details.display_with_details(),
            "Canvas request failed"
        );

        let empty_details = LockerError::network("Canvas request failed").with_details("   ");
        assert_eq!(empty_details.details(), Some("   "));
        assert_eq!(
            empty_details.display_with_details(),
            "Canvas request failed"
        );

        let duplicate_details =
            LockerError::network("Canvas API returned HTTP 503 Service Unavailable")
                .with_details("HTTP 503");
        assert_eq!(
            duplicate_details.display_with_details(),
            "Canvas API returned HTTP 503 Service Unavailable"
        );
    }
}
