pub mod gradescope;
pub mod matcher;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::auth::{external_account_id, StoredCredential};
use crate::error::LockerResult;
use crate::models::AuthMethod;
pub use crate::sync::ports::BoxFuture;

pub use matcher::{
    extract_course_codes, match_assignment, match_assignment_with_external_id, match_course,
    match_course_with_external_id, normalize_assignment_title, normalize_course_code,
    normalize_term, CanvasAssignmentCandidate, CanvasCourseCandidate, MatchConfidence,
    NormalizedAssignmentTitle, NormalizedCourseCode, NormalizedTerm, TermSeason,
};

/// Canonical external academic platform identifiers supported by Locker's zero-IT connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorPlatform {
    Gradescope,
}

impl ConnectorPlatform {
    /// Returns the canonical snake_case database & IPC string for this platform.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gradescope => "gradescope",
        }
    }

    /// Returns a clean human-readable display label for UI and Vault directory names.
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Gradescope => "Gradescope",
        }
    }

    /// Parses a platform string (case-insensitive) into `ConnectorPlatform`.
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gradescope" => Some(Self::Gradescope),
            _ => None,
        }
    }
}

impl From<ConnectorPlatform> for crate::models::ExternalPlatformKind {
    fn from(platform: ConnectorPlatform) -> Self {
        match platform {
            ConnectorPlatform::Gradescope => Self::Gradescope,
        }
    }
}

impl TryFrom<crate::models::ExternalPlatformKind> for ConnectorPlatform {
    type Error = ();

    fn try_from(kind: crate::models::ExternalPlatformKind) -> Result<Self, Self::Error> {
        match kind {
            crate::models::ExternalPlatformKind::Gradescope => Ok(Self::Gradescope),
            _ => Err(()),
        }
    }
}

impl fmt::Display for ConnectorPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Verified user identity and account metadata returned by `ExternalPlatformConnector::verify_account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalAccountProfile {
    pub platform: ConnectorPlatform,
    pub base_url: String,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub external_user_id: String,
    pub user_name: Option<String>,
    pub user_email: Option<String>,
    pub metadata_json: Option<String>,
}

impl ExternalAccountProfile {
    /// Computes the canonical 32-character lowercase hex account identifier persisted in
    /// `external_accounts.id` and used as the credential-store key suffix.
    pub fn deterministic_account_id(&self) -> String {
        external_account_id(
            self.platform.as_str(),
            &self.base_url,
            &self.external_user_id,
        )
    }
}

/// Remote course, workspace, or repository discovered from a connected external platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteExternalCourse {
    pub platform: ConnectorPlatform,
    pub external_course_id: String,
    pub code: Option<String>,
    pub name: String,
    pub term: Option<String>,
    pub role: Option<String>,
    pub source_url: Option<String>,
    pub metadata_json: Option<String>,
}

/// Incremental progress update emitted during an external platform sync run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncProgress {
    pub platform: ConnectorPlatform,
    pub external_course_id: String,
    pub course_id: Option<i64>,
    pub stage: String,
    pub message: String,
    pub items_done: u64,
    pub items_total: Option<u64>,
}

/// Metadata for a single file downloaded or staged by an external connector
/// (e.g. Gradescope `original_pdf` / `graded_pdf` / `code_file` / `repo_archive`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncFilePayload {
    pub file_role: String,
    pub display_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub source_url: Option<String>,
    pub local_path: Option<String>,
    pub sha256: Option<String>,
}

/// Normalized external submission payload produced by Gradescope sync
/// for persistence into `external_submissions` + `external_submission_files`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSubmissionPayload {
    pub platform: ConnectorPlatform,
    pub external_assignment_id: Option<String>,
    pub external_submission_id: Option<String>,
    pub title: String,
    pub source_url: Option<String>,
    pub status: Option<String>,
    pub score: Option<f64>,
    pub max_score: Option<f64>,
    pub submitted_at: Option<String>,
    pub rubric_json: Option<String>,
    pub autograder_json: Option<String>,
    pub regrades_json: Option<String>,
    pub feedback_markdown: Option<String>,
    pub files: Vec<ExternalSyncFilePayload>,
}

/// Aggregate result returned after syncing a linked external course.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSyncOutcome {
    pub submissions: Vec<ExternalSubmissionPayload>,
    pub files: Vec<ExternalSyncFilePayload>,
    pub submissions_synced: u64,
    pub files_downloaded: u64,
    pub warnings: Vec<String>,
}

/// Object-safe, strictly read-only external platform connector boundary.
///
/// Implementors MUST uphold Locker's read-only (`GET`/`HEAD` only) and cross-origin
/// credential-isolation invariants (never forwarding session cookies or API tokens across
/// S3/CDN redirects).
pub trait ExternalPlatformConnector: Send + Sync {
    /// Returns the canonical platform kind implemented by this connector.
    fn platform_kind(&self) -> ConnectorPlatform;

    /// Verifies `credential` against a read-only identity endpoint and returns account metadata.
    fn verify_account<'a>(
        &'a self,
        credential: &'a StoredCredential,
    ) -> BoxFuture<'a, LockerResult<ExternalAccountProfile>>;

    /// Discovers remote courses, workspaces, or repositories accessible under `credential`.
    fn discover_remote_courses<'a>(
        &'a self,
        credential: &'a StoredCredential,
    ) -> BoxFuture<'a, LockerResult<Vec<RemoteExternalCourse>>>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    struct StubConnector;

    impl ExternalPlatformConnector for StubConnector {
        fn platform_kind(&self) -> ConnectorPlatform {
            ConnectorPlatform::Gradescope
        }

        fn verify_account<'a>(
            &'a self,
            credential: &'a StoredCredential,
        ) -> BoxFuture<'a, LockerResult<ExternalAccountProfile>> {
            let base_url = credential.base_url().to_string();
            let auth_method = credential.auth_method();
            Box::pin(async move {
                Ok(ExternalAccountProfile {
                    platform: ConnectorPlatform::Gradescope,
                    base_url,
                    display_name: "Gradescope".to_string(),
                    auth_method,
                    external_user_id: "gs-42".to_string(),
                    user_name: Some("Ada Lovelace".to_string()),
                    user_email: Some("ada@northstate.edu".to_string()),
                    metadata_json: None,
                })
            })
        }

        fn discover_remote_courses<'a>(
            &'a self,
            _credential: &'a StoredCredential,
        ) -> BoxFuture<'a, LockerResult<Vec<RemoteExternalCourse>>> {
            Box::pin(async move {
                Ok(vec![RemoteExternalCourse {
                    platform: ConnectorPlatform::Gradescope,
                    external_course_id: "100200".to_string(),
                    code: Some("CS 4510".to_string()),
                    name: "Automata and Complexity".to_string(),
                    term: Some("Fall 2019".to_string()),
                    role: Some("student".to_string()),
                    source_url: Some("https://www.gradescope.com/courses/100200".to_string()),
                    metadata_json: None,
                }])
            })
        }
    }

    #[test]
    fn platform_kind_serializes_exact_snake_case_wire_values() {
        assert_eq!(
            serde_json::to_value(ConnectorPlatform::Gradescope).unwrap(),
            "gradescope"
        );
        assert_eq!(
            serde_json::from_str::<ConnectorPlatform>("\"gradescope\"").unwrap(),
            ConnectorPlatform::Gradescope
        );
        assert_eq!(
            ConnectorPlatform::from_str_opt("Gradescope"),
            Some(ConnectorPlatform::Gradescope)
        );
        assert_eq!(ConnectorPlatform::from_str_opt("github"), None);
        assert_eq!(ConnectorPlatform::from_str_opt("ed_discussion"), None);
        assert_eq!(
            crate::models::ExternalPlatformKind::from(ConnectorPlatform::Gradescope),
            crate::models::ExternalPlatformKind::Gradescope
        );
        assert_eq!(
            ConnectorPlatform::try_from(crate::models::ExternalPlatformKind::Gradescope),
            Ok(ConnectorPlatform::Gradescope)
        );
        assert!(ConnectorPlatform::try_from(crate::models::ExternalPlatformKind::Github).is_err());
        assert!(
            ConnectorPlatform::try_from(crate::models::ExternalPlatformKind::EdDiscussion).is_err()
        );
        assert!(ConnectorPlatform::try_from(crate::models::ExternalPlatformKind::Piazza).is_err());
    }

    #[tokio::test]
    async fn connector_trait_is_object_safe_and_camel_case_serializable() {
        let connector: Arc<dyn ExternalPlatformConnector> = Arc::new(StubConnector);
        assert_eq!(connector.platform_kind(), ConnectorPlatform::Gradescope);

        let cred = StoredCredential::PersonalAccessToken {
            base_url: "https://www.gradescope.com".to_string(),
            token: "dummy".to_string(),
        };
        let profile = connector.verify_account(&cred).await.unwrap();
        assert_eq!(profile.deterministic_account_id().len(), 32);

        let profile_json = serde_json::to_value(&profile).unwrap();
        assert_eq!(profile_json["platform"], "gradescope");
        assert_eq!(profile_json["externalUserId"], "gs-42");

        let courses = connector.discover_remote_courses(&cred).await.unwrap();
        assert_eq!(courses.len(), 1);
        let course_json = serde_json::to_value(&courses[0]).unwrap();
        assert_eq!(course_json["externalCourseId"], "100200");
    }
}
