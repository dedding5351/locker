use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::models::EnrollmentState;

/// Deserializes `null` as `T::default()`, handling Canvas API fields that sometimes emit `null`
/// instead of omitting a key or sending an empty array/default value.
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Deserializes a JSON string, integer, or null into a `String` (Canvas rubric IDs and rating IDs
/// may appear as either strings or numbers across Canvas versions).
fn deserialize_string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNum {
        Str(String),
        Int(i64),
        Uint(u64),
        Float(f64),
    }

    match Option::<StringOrNum>::deserialize(deserializer)? {
        Some(StringOrNum::Str(s)) => Ok(s),
        Some(StringOrNum::Int(n)) => Ok(n.to_string()),
        Some(StringOrNum::Uint(n)) => Ok(n.to_string()),
        Some(StringOrNum::Float(n)) => Ok(n.to_string()),
        None => Ok(String::new()),
    }
}

/// Deserializes an optional JSON string or integer into `Option<String>`.
fn deserialize_opt_string_or_number<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrNum {
        Str(String),
        Int(i64),
        Uint(u64),
        Float(f64),
    }

    match Option::<StringOrNum>::deserialize(deserializer)? {
        Some(StringOrNum::Str(s)) => Ok(Some(s)),
        Some(StringOrNum::Int(n)) => Ok(Some(n.to_string())),
        Some(StringOrNum::Uint(n)) => Ok(Some(n.to_string())),
        Some(StringOrNum::Float(n)) => Ok(Some(n.to_string())),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasUser {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub short_name: Option<String>,
    #[serde(default)]
    pub sortable_name: Option<String>,
    #[serde(default)]
    pub login_id: Option<String>,
    #[serde(default)]
    pub primary_email: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

impl CanvasUser {
    pub fn best_email(&self) -> Option<&str> {
        self.primary_email
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.email.as_deref().filter(|s| !s.trim().is_empty()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasTerm {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub end_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasTeacher {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_image_url: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasEnrollment {
    #[serde(rename = "type", default)]
    pub enrollment_type: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub enrollment_state: Option<String>,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub computed_current_score: Option<f64>,
    #[serde(default)]
    pub computed_final_score: Option<f64>,
    #[serde(default)]
    pub computed_current_grade: Option<String>,
    #[serde(default)]
    pub computed_final_grade: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasCourse {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub course_code: Option<String>,
    #[serde(default)]
    pub workflow_state: Option<String>,
    #[serde(default)]
    pub enrollment_term_id: Option<i64>,
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub end_at: Option<String>,
    #[serde(default)]
    pub access_restricted_by_date: Option<bool>,
    #[serde(default)]
    pub syllabus_body: Option<String>,
    #[serde(default)]
    pub image_download_url: Option<String>,
    #[serde(default)]
    pub default_view: Option<String>,
    #[serde(default)]
    pub term: Option<CanvasTerm>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub teachers: Vec<CanvasTeacher>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub enrollments: Vec<CanvasEnrollment>,
}

impl CanvasCourse {
    /// Returns true if Canvas restricted access to this concluded course shell.
    pub fn is_access_restricted(&self) -> bool {
        self.access_restricted_by_date.unwrap_or(false)
            || self
                .name
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
    }

    pub fn display_name(&self) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Course {} (Access Restricted by School)", self.id))
    }

    pub fn display_code(&self) -> String {
        self.course_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("COURSE-{}", self.id))
    }

    pub fn term_name(&self) -> String {
        self.term
            .as_ref()
            .and_then(|t| t.name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "Undated".to_string())
    }

    pub fn instructor_names(&self) -> Vec<String> {
        self.teachers
            .iter()
            .filter_map(|t| t.display_name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    pub fn derived_enrollment_state(&self) -> EnrollmentState {
        let states: Vec<&str> = self
            .enrollments
            .iter()
            .filter_map(|e| e.enrollment_state.as_deref())
            .collect();

        if states.iter().any(|s| s.eq_ignore_ascii_case("active")) {
            return EnrollmentState::Active;
        }
        if states.iter().any(|s| {
            s.eq_ignore_ascii_case("invited") || s.eq_ignore_ascii_case("creation_pending")
        }) {
            return EnrollmentState::Invited;
        }
        if states.iter().any(|s| s.eq_ignore_ascii_case("completed"))
            || self
                .workflow_state
                .as_deref()
                .map(|w| w.eq_ignore_ascii_case("completed"))
                .unwrap_or(false)
        {
            return EnrollmentState::Completed;
        }
        if self
            .workflow_state
            .as_deref()
            .map(|w| w.eq_ignore_ascii_case("available"))
            .unwrap_or(false)
        {
            return EnrollmentState::Active;
        }
        EnrollmentState::Other
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasModule {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default)]
    pub workflow_state: Option<String>,
    #[serde(default)]
    pub items_count: Option<i64>,
    #[serde(default)]
    pub items_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub items: Vec<CanvasModuleItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasModuleItem {
    pub id: i64,
    #[serde(default)]
    pub module_id: Option<i64>,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default)]
    pub indent: Option<i64>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub item_type: String,
    #[serde(default)]
    pub content_id: Option<i64>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub new_tab: Option<bool>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default)]
    pub content_details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasCourseTab {
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub id: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub full_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub label: String,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(rename = "type", default)]
    pub tab_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasExternalTool {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub custom_fields: Option<HashMap<String, serde_json::Value>>,
    #[serde(default)]
    pub course_navigation: Option<serde_json::Value>,
}

impl CanvasExternalTool {
    /// Resolves the best launch/target URL for an external tool (including Canvas Redirect Tool's
    /// `custom_fields.url` when present).
    pub fn resolved_launch_url(&self) -> Option<String> {
        if let Some(ref cf) = self.custom_fields {
            if let Some(val) = cf.get("url").and_then(|v| v.as_str()) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasAssignmentGroup {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(default)]
    pub group_weight: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasPageSummary {
    #[serde(default)]
    pub page_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub front_page: bool,
    #[serde(default)]
    pub locked_for_user: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasPage {
    #[serde(default)]
    pub page_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub front_page: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub locked_for_user: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasFolder {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub parent_folder_id: Option<i64>,
    #[serde(default)]
    pub files_count: Option<i64>,
    #[serde(default)]
    pub folders_count: Option<i64>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub locked: Option<bool>,
    #[serde(default)]
    pub locked_for_user: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasFile {
    pub id: i64,
    #[serde(default)]
    pub folder_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub filename: String,
    #[serde(rename = "content-type", alias = "content_type", default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub size: u64,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default)]
    pub mime_class: Option<String>,
    #[serde(default)]
    pub locked: Option<bool>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub locked_for_user: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasRubricRating {
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default)]
    pub long_description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub points: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasRubricCriterion {
    #[serde(default, deserialize_with = "deserialize_string_or_number")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default)]
    pub long_description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub points: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ratings: Vec<CanvasRubricRating>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasRubricAssessment {
    #[serde(default, deserialize_with = "deserialize_opt_string_or_number")]
    pub rating_id: Option<String>,
    #[serde(default)]
    pub points: Option<f64>,
    #[serde(default)]
    pub comments: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasExternalToolTagAttributes {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub new_tab: Option<bool>,
    #[serde(default)]
    pub resource_link_id: Option<String>,
    #[serde(default)]
    pub content_id: Option<i64>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub external_data: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasMediaComment {
    #[serde(rename = "content-type", alias = "content_type", default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub media_id: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasSubmissionAttachment {
    pub id: i64,
    #[serde(default)]
    pub folder_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub filename: String,
    #[serde(rename = "content-type", alias = "content_type", default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub size: u64,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub mime_class: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasSubmissionComment {
    pub id: i64,
    #[serde(default)]
    pub author_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub author_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub comment: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub edited_at: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<CanvasSubmissionAttachment>,
    #[serde(default)]
    pub media_comment: Option<CanvasMediaComment>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasSubmission {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub assignment_id: Option<i64>,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub attempt: Option<i64>,
    #[serde(default)]
    pub workflow_state: Option<String>,
    #[serde(default)]
    pub submission_type: Option<String>,
    #[serde(default)]
    pub submitted_at: Option<String>,
    #[serde(default)]
    pub graded_at: Option<String>,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub grade: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub late: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub missing: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub external_tool_url: Option<String>,
    #[serde(default)]
    pub media_comment: Option<CanvasMediaComment>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<CanvasSubmissionAttachment>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub submission_comments: Vec<CanvasSubmissionComment>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub discussion_entries: Vec<CanvasDiscussionEntry>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub submission_history: Vec<CanvasSubmission>,
    #[serde(default)]
    pub rubric_assessment: Option<HashMap<String, CanvasRubricAssessment>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasAssignment {
    pub id: i64,
    #[serde(default)]
    pub course_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub unlock_at: Option<String>,
    #[serde(default)]
    pub lock_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub points_possible: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub submission_types: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub rubric: Vec<CanvasRubricCriterion>,
    #[serde(default)]
    pub submission: Option<CanvasSubmission>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default)]
    pub has_submitted_submissions: Option<bool>,
    #[serde(default)]
    pub external_tool_tag_attributes: Option<CanvasExternalToolTagAttributes>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub is_quiz_lti_assignment: bool,
    #[serde(default)]
    pub quiz_id: Option<i64>,
    #[serde(default)]
    pub assignment_group_id: Option<i64>,
    #[serde(default)]
    pub annotatable_attachment_id: Option<i64>,
    #[serde(default)]
    pub turnitin_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionAuthor {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_image_url: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionAttachment {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub filename: String,
    #[serde(rename = "content-type", alias = "content_type", default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionTopic {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub posted_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub last_reply_at: Option<String>,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub author: Option<CanvasDiscussionAuthor>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub is_announcement: bool,
    #[serde(default)]
    pub discussion_subentry_count: Option<i64>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default)]
    pub locked: Option<bool>,
    #[serde(default)]
    pub context_code: Option<String>,
    #[serde(default)]
    pub assignment_id: Option<i64>,
    #[serde(default)]
    pub group_category_id: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub attachments: Vec<CanvasDiscussionAttachment>,
}

impl CanvasDiscussionTopic {
    pub fn resolved_author_name(&self) -> Option<&str> {
        self.user_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.author
                    .as_ref()
                    .and_then(|a| a.display_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
            })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionParticipant {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name: String,
    #[serde(default)]
    pub avatar_image_url: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionEntry {
    pub id: i64,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub parent_id: Option<i64>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub attachment: Option<CanvasDiscussionAttachment>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub replies: Vec<CanvasDiscussionEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasDiscussionView {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub participants: Vec<CanvasDiscussionParticipant>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub view: Vec<CanvasDiscussionEntry>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub unread_entries: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasQuiz {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub quiz_type: Option<String>,
    #[serde(default)]
    pub points_possible: Option<f64>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub time_limit: Option<i64>,
    #[serde(default)]
    pub question_count: Option<i64>,
    #[serde(default)]
    pub published: Option<bool>,
    #[serde(default)]
    pub assignment_id: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasQuizSubmission {
    pub id: i64,
    #[serde(default)]
    pub quiz_id: Option<i64>,
    #[serde(default)]
    pub user_id: Option<i64>,
    #[serde(default)]
    pub submission_id: Option<i64>,
    #[serde(default)]
    pub attempt: Option<i64>,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub kept_score: Option<f64>,
    #[serde(default)]
    pub quiz_points_possible: Option<f64>,
    #[serde(default)]
    pub workflow_state: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasQuizSubmissionsEnvelope {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub quiz_submissions: Vec<CanvasQuizSubmission>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasQuizSubmissionQuestion {
    pub id: i64,
    #[serde(default)]
    pub quiz_id: Option<i64>,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(default)]
    pub question_name: Option<String>,
    #[serde(default)]
    pub question_type: Option<String>,
    #[serde(default)]
    pub question_text: Option<String>,
    #[serde(default)]
    pub points_possible: Option<f64>,
    #[serde(default)]
    pub answers: Option<serde_json::Value>,
    #[serde(default)]
    pub answer: Option<serde_json::Value>,
    #[serde(default)]
    pub flagged: Option<bool>,
    #[serde(default)]
    pub correct: Option<serde_json::Value>,
    #[serde(default)]
    pub neutral_comments: Option<String>,
    #[serde(default)]
    pub correct_comments: Option<String>,
    #[serde(default)]
    pub incorrect_comments: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasQuizSubmissionQuestionsEnvelope {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub quiz_submission_questions: Vec<CanvasQuizSubmissionQuestion>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerates_canvas_null_fields_and_hyphenated_content_type() {
        let file_json = r#"{
            "id": 5001,
            "display_name": "Lecture 01.pdf",
            "filename": "Lecture+01.pdf",
            "content-type": "application/pdf",
            "size": null,
            "url": "https://canvas.school.edu/files/5001/download"
        }"#;
        let file: CanvasFile = serde_json::from_str(file_json).unwrap();
        assert_eq!(file.id, 5001);
        assert_eq!(file.content_type.as_deref(), Some("application/pdf"));
        assert_eq!(file.size, 0);

        let assignment_json = r#"{
            "id": 1001,
            "name": "HW 01",
            "submission_types": null,
            "rubric": [
                {
                    "id": 12,
                    "description": "Correctness",
                    "points": 60,
                    "ratings": [
                        { "id": 100, "description": "Full Marks", "points": 60 }
                    ]
                }
            ],
            "submission": {
                "id": 99,
                "workflow_state": "graded",
                "attachments": null,
                "submission_comments": null,
                "rubric_assessment": {
                    "12": { "rating_id": 100, "points": 58.0, "comments": "Nice!" }
                }
            }
        }"#;
        let assignment: CanvasAssignment = serde_json::from_str(assignment_json).unwrap();
        assert_eq!(assignment.rubric[0].id, "12");
        assert_eq!(assignment.rubric[0].ratings[0].id, "100");
        let assessment = assignment
            .submission
            .as_ref()
            .unwrap()
            .rubric_assessment
            .as_ref()
            .unwrap()
            .get("12")
            .unwrap();
        assert_eq!(assessment.rating_id.as_deref(), Some("100"));
        assert_eq!(assessment.points, Some(58.0));
    }

    #[test]
    fn deserializes_phase1_external_tools_submissions_discussions_and_quizzes() {
        let tab: CanvasCourseTab = serde_json::from_str(
            r#"{
                "id": "context_external_tool_42",
                "label": "Gradescope",
                "type": "external",
                "full_url": "https://canvas.school.edu/courses/101/external_tools/42",
                "position": 5
            }"#,
        )
        .unwrap();
        assert_eq!(tab.id, "context_external_tool_42");
        assert_eq!(tab.tab_type.as_deref(), Some("external"));

        let tool: CanvasExternalTool = serde_json::from_str(
            r#"{
                "id": 42,
                "name": "Course Website",
                "domain": "course-notes.github.io",
                "url": "https://redirect.example.com",
                "custom_fields": { "url": "https://course-notes.github.io/2025CS340/toc.html" }
            }"#,
        )
        .unwrap();
        assert_eq!(
            tool.resolved_launch_url().as_deref(),
            Some("https://course-notes.github.io/2025CS340/toc.html")
        );

        let assign: CanvasAssignment = serde_json::from_str(
            r#"{
                "id": 777,
                "name": "HW 1",
                "is_quiz_lti_assignment": false,
                "quiz_id": 88,
                "assignment_group_id": 9,
                "annotatable_attachment_id": 55,
                "turnitin_enabled": true,
                "external_tool_tag_attributes": {
                    "url": "https://www.gradescope.com/lti/assignments/123",
                    "new_tab": true,
                    "resource_link_id": "abc",
                    "content_id": 42
                },
                "submission": {
                    "id": 999,
                    "external_tool_url": "https://www.gradescope.com/courses/1/assignments/2",
                    "media_comment": {
                        "content-type": "video/mp4",
                        "display_name": "demo.mp4",
                        "media_id": "m_1",
                        "url": "https://media.example.com/demo.mp4"
                    },
                    "attachments": [
                        {
                            "id": 10,
                            "display_name": "hw1.pdf",
                            "filename": "hw1.pdf",
                            "preview_url": "/courses/101/assignments/777/submissions/1?preview=1"
                        }
                    ],
                    "discussion_entries": [
                        {
                            "id": 20,
                            "message": "<p>My graded post</p>",
                            "attachment": {
                                "id": 21,
                                "display_name": "diagram.png",
                                "filename": "diagram.png",
                                "url": "https://canvas.school.edu/files/21/download"
                            }
                        }
                    ],
                    "submission_history": [
                        { "id": 999, "attempt": 1 },
                        { "id": 999, "attempt": 2 }
                    ]
                }
            }"#,
        )
        .unwrap();
        assert_eq!(assign.quiz_id, Some(88));
        assert_eq!(assign.assignment_group_id, Some(9));
        assert_eq!(assign.annotatable_attachment_id, Some(55));
        assert_eq!(assign.turnitin_enabled, Some(true));
        assert_eq!(
            assign
                .external_tool_tag_attributes
                .as_ref()
                .and_then(|a| a.url.as_deref()),
            Some("https://www.gradescope.com/lti/assignments/123")
        );
        let sub = assign.submission.as_ref().unwrap();
        assert_eq!(sub.submission_history.len(), 2);
        assert_eq!(sub.discussion_entries.len(), 1);
        assert!(sub.discussion_entries[0].attachment.is_some());
        assert_eq!(
            sub.attachments[0].preview_url.as_deref(),
            Some("/courses/101/assignments/777/submissions/1?preview=1")
        );
        assert_eq!(
            sub.media_comment
                .as_ref()
                .and_then(|m| m.display_name.as_deref()),
            Some("demo.mp4")
        );

        let topic: CanvasDiscussionTopic = serde_json::from_str(
            r#"{
                "id": 300,
                "title": "Exam 1 Solutions",
                "attachments": [
                    {
                        "id": 301,
                        "display_name": "exam1_sol.pdf",
                        "filename": "exam1_sol.pdf",
                        "content-type": "application/pdf",
                        "url": "https://canvas.school.edu/files/301/download",
                        "size": 1024
                    }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(topic.attachments.len(), 1);
        assert_eq!(topic.attachments[0].id, Some(301));

        let qenv: CanvasQuizSubmissionQuestionsEnvelope = serde_json::from_str(
            r#"{
                "quiz_submission_questions": [
                    {
                        "id": 1,
                        "position": 1,
                        "question_name": "Q1",
                        "question_type": "short_answer_question",
                        "question_text": "<p>What is TCP?</p>",
                        "answer": "Transmission Control Protocol",
                        "correct": true
                    }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(qenv.quiz_submission_questions.len(), 1);
    }
}
