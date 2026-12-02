pub mod activity;
pub mod adapters;
pub mod course_sync;
pub mod events;
pub mod external_sync;
pub mod external_sync_runner;
pub mod orchestrator;
pub mod ports;
pub mod reconciliation;
pub mod scheduler;

#[cfg(test)]
mod tests;

pub use adapters::{
    CanvasClientSyncSource, DatabaseSyncStorage, FtsSearchIndexer, KeychainCredentialProvider,
    VaultLayoutSink,
};

pub use course_sync::{
    CourseProgressCallback, CourseSyncEngine, CourseSyncOutcome, SyncControl,
    BINARY_DOWNLOAD_CONCURRENCY, HARVESTER_CONCURRENCY,
};
pub use events::{
    NoopEventSink, RecordedSyncEvent, RecordingEventSink, SyncEventSink, TauriEventSink,
};
pub use external_sync_runner::{
    ExternalSyncEventSink, ExternalSyncManager, NoopExternalSyncEventSink,
    RecordedExternalSyncEvent, RecordingExternalSyncEventSink, TauriExternalSyncEventSink,
};
pub use orchestrator::SyncOrchestrator;
pub use ports::{
    AssignmentRecord, BinaryIndexRequest, BoxFuture, CanvasAssignmentData, CanvasCourseData,
    CanvasFileData, CanvasFolderData, CanvasModuleData, CanvasModuleItemData, CanvasPageData,
    CanvasPageSummaryData, CanvasPostData, CanvasPostReplyData, CanvasQuizData,
    CanvasRubricAssessmentEntry, CanvasSubmissionAttachmentData, CanvasSubmissionCommentData,
    CanvasSubmissionData, CanvasSyncSource, ContentReferenceRecord, CourseSyncRecord,
    ExistingFileState, ExistingPageState, FileRecord, LinkedResourceRecord, ModuleItemRecord,
    ModuleRecord, PageRecord, PostRecord, PostReplyRecord, SearchIndexDocument, SearchIndexer,
    SubmissionAttachmentRecord, SubmissionCommentRecord, SubmissionRecord, SyncCourseTarget,
    SyncCredentialProvider, SyncRunRecord, SyncStorage, VaultItemKind, VaultPathContext, VaultSink,
    WrittenFile,
};
pub use reconciliation::{
    reconcile_all_unmatched_links, reconcile_course_links_only,
    reconcile_external_links_for_course, ReconciliationOutcome,
};
pub use scheduler::AutoSyncManager;
