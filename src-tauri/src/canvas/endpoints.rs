use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};

use crate::canvas::client::{CanvasClient, ConditionalResponse, HttpValidators};
use crate::canvas::models::{
    CanvasAssignment, CanvasAssignmentGroup, CanvasCourse, CanvasCourseTab, CanvasDiscussionTopic,
    CanvasDiscussionView, CanvasExternalTool, CanvasFile, CanvasFolder, CanvasModule,
    CanvasModuleItem, CanvasPage, CanvasPageSummary, CanvasQuiz, CanvasQuizSubmission,
    CanvasQuizSubmissionQuestion, CanvasQuizSubmissionQuestionsEnvelope,
    CanvasQuizSubmissionsEnvelope, CanvasSubmission, CanvasUser,
};
use crate::error::LockerResult;

/// Path segment percent-encoding set per RFC 3986 (encodes spaces, slashes, `?`, `#`, `%`, etc.).
const PATH_SEGMENT_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}');

impl CanvasClient {
    /// Fetches the authenticated user's Canvas profile (`GET /api/v1/users/self`).
    pub async fn get_current_user(&self) -> LockerResult<CanvasUser> {
        self.get_json("/api/v1/users/self").await
    }

    /// Lists all active, completed, and invited/pending courses with term, syllabus, teachers,
    /// course image, and total score metadata.
    pub async fn list_courses(&self) -> LockerResult<Vec<CanvasCourse>> {
        self.get_paginated_with_query(
            "/api/v1/courses",
            &[
                ("enrollment_state[]", "active"),
                ("enrollment_state[]", "completed"),
                ("enrollment_state[]", "invited_or_pending"),
                ("include[]", "term"),
                ("include[]", "syllabus_body"),
                ("include[]", "teachers"),
                ("include[]", "course_image"),
                ("include[]", "total_scores"),
            ],
        )
        .await
    }

    /// Fetches a single course including its full `syllabus_body`, term, and teacher metadata.
    pub async fn get_course_with_syllabus(&self, course_id: i64) -> LockerResult<CanvasCourse> {
        self.get_json_with_query(
            &format!("/api/v1/courses/{course_id}"),
            &[
                ("include[]", "term"),
                ("include[]", "syllabus_body"),
                ("include[]", "teachers"),
                ("include[]", "course_image"),
                ("include[]", "total_scores"),
            ],
        )
        .await
    }

    /// Lists all modules for a course including embedded module items and content details.
    pub async fn list_modules(&self, course_id: i64) -> LockerResult<Vec<CanvasModule>> {
        self.get_paginated_with_query(
            &format!("/api/v1/courses/{course_id}/modules"),
            &[("include[]", "items"), ("include[]", "content_details")],
        )
        .await
    }

    /// Conditional variant of `list_modules` supporting HTTP `If-None-Match` / `304 Not Modified`.
    pub async fn list_modules_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasModule>>> {
        self.get_paginated_with_query_conditional(
            &format!("/api/v1/courses/{course_id}/modules"),
            &[("include[]", "items"), ("include[]", "content_details")],
            validators,
        )
        .await
    }

    /// Lists all items for a single module (fallback when Canvas truncates inline module items).
    pub async fn list_module_items(
        &self,
        course_id: i64,
        module_id: i64,
    ) -> LockerResult<Vec<CanvasModuleItem>> {
        self.get_paginated_with_query(
            &format!("/api/v1/courses/{course_id}/modules/{module_id}/items"),
            &[("include[]", "content_details")],
        )
        .await
    }

    /// Lists navigation tabs for a course (`GET /api/v1/courses/:id/tabs`).
    /// Strictly read-only; discovers external LTI navigation tabs such as Gradescope, Piazza, and Ed Discussion.
    pub async fn list_course_tabs(&self, course_id: i64) -> LockerResult<Vec<CanvasCourseTab>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/tabs"))
            .await
    }

    /// Lists visible course navigation external tools (`GET /api/v1/courses/:id/external_tools/visible_course_nav_tools`).
    /// Strictly read-only; resolves external tool domains, URLs, and Redirect Tool targets.
    pub async fn list_visible_course_nav_tools(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CanvasExternalTool>> {
        self.get_paginated(&format!(
            "/api/v1/courses/{course_id}/external_tools/visible_course_nav_tools"
        ))
        .await
    }

    /// Lists assignment groups for a course (`GET /api/v1/courses/:id/assignment_groups`).
    pub async fn list_assignment_groups(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CanvasAssignmentGroup>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/assignment_groups"))
            .await
    }

    /// Fetches the course's front page (`GET /api/v1/courses/:id/front_page`).
    /// Useful fallback when `/pages` returns HTTP 403/404.
    pub async fn get_front_page(&self, course_id: i64) -> LockerResult<CanvasPage> {
        self.get_json(&format!("/api/v1/courses/{course_id}/front_page"))
            .await
    }

    /// Lists page summaries for a course (`GET /api/v1/courses/:id/pages`).
    pub async fn list_pages(&self, course_id: i64) -> LockerResult<Vec<CanvasPageSummary>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/pages"))
            .await
    }

    /// Conditional variant of `list_pages` supporting HTTP `If-None-Match` / `304 Not Modified`.
    pub async fn list_pages_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasPageSummary>>> {
        self.get_paginated_with_query_conditional(
            &format!("/api/v1/courses/{course_id}/pages"),
            &[],
            validators,
        )
        .await
    }

    /// Fetches a full Canvas page including its HTML `body` by URL slug.
    pub async fn get_page(&self, course_id: i64, slug: &str) -> LockerResult<CanvasPage> {
        let encoded_slug = utf8_percent_encode(slug, PATH_SEGMENT_ENCODE_SET);
        self.get_json(&format!("/api/v1/courses/{course_id}/pages/{encoded_slug}"))
            .await
    }

    /// Lists all folders in a course (`GET /api/v1/courses/:id/folders`).
    pub async fn list_folders(&self, course_id: i64) -> LockerResult<Vec<CanvasFolder>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/folders"))
            .await
    }

    /// Lists all files in a course (`GET /api/v1/courses/:id/files`).
    /// May return `LockerError::CanvasForbidden` when an instructor disables the Files tab.
    pub async fn list_files(&self, course_id: i64) -> LockerResult<Vec<CanvasFile>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/files"))
            .await
    }

    /// Conditional variant of `list_files` supporting HTTP `If-None-Match` / `304 Not Modified`.
    pub async fn list_files_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasFile>>> {
        self.get_paginated_with_query_conditional(
            &format!("/api/v1/courses/{course_id}/files"),
            &[],
            validators,
        )
        .await
    }

    /// Fetches metadata for a single Canvas file by ID (`GET /api/v1/files/:file_id`).
    /// Useful for resolving files discovered in HTML or Modules when `/files` is restricted.
    pub async fn get_file(&self, file_id: i64) -> LockerResult<CanvasFile> {
        self.get_json(&format!("/api/v1/files/{file_id}")).await
    }

    /// Lists all assignments in a course along with the current student's submission,
    /// submission history, rubric assessment, and instructor/TA comments.
    ///
    /// Strictly read-only: NEVER requests `include[]=read_status` (which has a write side effect in Canvas).
    pub async fn list_assignments_with_submissions(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CanvasAssignment>> {
        self.get_paginated_with_query(
            &format!("/api/v1/courses/{course_id}/assignments"),
            &[
                ("include[]", "submission"),
                ("include[]", "submission_history"),
                ("include[]", "rubric_assessment"),
                ("include[]", "submission_comments"),
            ],
        )
        .await
    }

    /// Conditional variant of `list_assignments_with_submissions`.
    pub async fn list_assignments_with_submissions_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasAssignment>>> {
        self.get_paginated_with_query_conditional(
            &format!("/api/v1/courses/{course_id}/assignments"),
            &[
                ("include[]", "submission"),
                ("include[]", "submission_history"),
                ("include[]", "rubric_assessment"),
                ("include[]", "submission_comments"),
            ],
            validators,
        )
        .await
    }

    /// Fetches the current student's submission for a single assignment (fallback when
    /// inline submission details are omitted by the assignments index).
    ///
    /// Strictly read-only: NEVER requests `include[]=read_status`.
    pub async fn get_self_submission(
        &self,
        course_id: i64,
        assignment_id: i64,
    ) -> LockerResult<CanvasSubmission> {
        self.get_json_with_query(
            &format!("/api/v1/courses/{course_id}/assignments/{assignment_id}/submissions/self"),
            &[
                ("include[]", "submission_comments"),
                ("include[]", "submission_history"),
                ("include[]", "rubric_assessment"),
            ],
        )
        .await
    }

    /// Lists all course announcements across the full historical date window.
    pub async fn list_announcements(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CanvasDiscussionTopic>> {
        let context_code = format!("course_{course_id}");
        self.get_paginated_with_query(
            "/api/v1/announcements",
            &[
                ("context_codes[]", context_code.as_str()),
                ("start_date", "2010-01-01"),
                ("end_date", "2099-01-01"),
            ],
        )
        .await
    }

    /// Conditional variant of `list_announcements`.
    pub async fn list_announcements_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasDiscussionTopic>>> {
        let context_code = format!("course_{course_id}");
        self.get_paginated_with_query_conditional(
            "/api/v1/announcements",
            &[
                ("context_codes[]", context_code.as_str()),
                ("start_date", "2010-01-01"),
                ("end_date", "2099-01-01"),
            ],
            validators,
        )
        .await
    }

    /// Lists all discussion topics for a course.
    pub async fn list_discussion_topics(
        &self,
        course_id: i64,
    ) -> LockerResult<Vec<CanvasDiscussionTopic>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/discussion_topics"))
            .await
    }

    /// Conditional variant of `list_discussion_topics`.
    pub async fn list_discussion_topics_conditional(
        &self,
        course_id: i64,
        validators: Option<&HttpValidators>,
    ) -> LockerResult<ConditionalResponse<Vec<CanvasDiscussionTopic>>> {
        self.get_paginated_with_query_conditional(
            &format!("/api/v1/courses/{course_id}/discussion_topics"),
            &[],
            validators,
        )
        .await
    }

    /// Fetches the nested reply tree and participant directory for a discussion topic.
    pub async fn get_discussion_view(
        &self,
        course_id: i64,
        topic_id: i64,
    ) -> LockerResult<CanvasDiscussionView> {
        self.get_json(&format!(
            "/api/v1/courses/{course_id}/discussion_topics/{topic_id}/view"
        ))
        .await
    }

    /// Lists classic Canvas quiz metadata for a course (best-effort; may return 403/404).
    pub async fn list_quizzes(&self, course_id: i64) -> LockerResult<Vec<CanvasQuiz>> {
        self.get_paginated(&format!("/api/v1/courses/{course_id}/quizzes"))
            .await
    }

    /// Lists the student's submissions for a classic Canvas quiz (best-effort; may return 401/403/404).
    pub async fn list_quiz_submissions(
        &self,
        course_id: i64,
        quiz_id: i64,
    ) -> LockerResult<Vec<CanvasQuizSubmission>> {
        let env: CanvasQuizSubmissionsEnvelope = self
            .get_json(&format!(
                "/api/v1/courses/{course_id}/quizzes/{quiz_id}/submissions"
            ))
            .await?;
        Ok(env.quiz_submissions)
    }

    /// Lists questions and student answers/feedback for a classic Canvas quiz submission
    /// (best-effort; returns 401/403 when instructor hides quiz results).
    pub async fn list_quiz_submission_questions(
        &self,
        quiz_submission_id: i64,
    ) -> LockerResult<Vec<CanvasQuizSubmissionQuestion>> {
        let env: CanvasQuizSubmissionQuestionsEnvelope = self
            .get_json(&format!(
                "/api/v1/quiz_submissions/{quiz_submission_id}/questions"
            ))
            .await?;
        Ok(env.quiz_submission_questions)
    }
}
