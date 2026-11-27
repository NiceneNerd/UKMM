//! Typed errors for host/open operations, so frontends can branch on variants
//! instead of matching English error strings.

use uk_content::{ContextData, UKError};

/// Errors with a stable, matchable identity.
#[derive(Debug, Clone, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum AppError {
    /// The mod targets a different platform than the current mode.
    #[error("Mod is for {0}, current mode is {1}")]
    WrongPlatform(String, String),
    /// A required master mod (dependency) is not installed.
    #[error("Could not find required mod dependency {name} (version {version})")]
    MissingMasters { name: String, version: String },
    /// No game dump is configured for the current platform.
    #[error("No dump available for current platform")]
    DumpMissing,
    /// The offered update has no asset for this platform.
    #[error("No matching platform for update")]
    UpdateUnavailable,
    /// The session worker is no longer accepting commands.
    #[error("The session worker is no longer available")]
    WorkerUnavailable,
    /// An error with structured content data recovered from a content error.
    #[error("{message}")]
    WithContext {
        message: String,
        context: Box<ContextData>,
    },
    /// Anything else, kept as its debug chain.
    #[error("{0}")]
    Other(String),
}

impl AppError {
    /// Converts an anyhow error, preserving typed errors and content context.
    pub fn from_anyhow(e: anyhow::Error) -> Self {
        if let Some(error) = e.chain().find_map(|cause| cause.downcast_ref::<AppError>()) {
            return error.clone();
        }

        let context = e
            .chain()
            .find_map(|cause| cause.downcast_ref::<UKError>())
            .and_then(UKError::context_data);
        let message = format!("{e:?}");
        match context {
            Some(context) => {
                Self::WithContext {
                    message,
                    context: Box::new(context),
                }
            }
            None => Self::Other(message),
        }
    }

    /// The structured content data attached to this error, when present.
    pub fn context_data(&self) -> Option<&ContextData> {
        match self {
            Self::WithContext { context, .. } => Some(context.as_ref()),
            _ => None,
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        Self::from_anyhow(e)
    }
}

#[cfg(test)]
mod tests {
    use uk_content::UKError;

    use super::*;

    #[test]
    fn content_context_survives_the_app_error_boundary() {
        let context: ContextData =
            serde_json::from_str(r#"{"Byml":"Null"}"#).expect("deserialize context data");
        let source = UKError::MissingAampKey("field", Box::new(Some(context)));
        let error = anyhow::Error::new(source).context("outer context");

        let app_error = AppError::from_anyhow(error);
        assert!(matches!(app_error, AppError::WithContext { .. }));
        assert!(app_error.context_data().is_some());
    }

    #[test]
    fn an_existing_app_error_is_preserved() {
        let source = AppError::DumpMissing;
        let error = anyhow::Error::new(source).context("outer context");

        assert!(matches!(
            AppError::from_anyhow(error),
            AppError::DumpMissing
        ));
    }
}
