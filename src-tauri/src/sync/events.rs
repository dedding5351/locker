use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Runtime};

use crate::models::{
    AutoSyncStatus, SyncAuthRequiredEvent, SyncCourseUpdatedEvent, SyncFinishedEvent,
    SyncProgressEvent, SyncWarningEvent, EVENT_AUTO_SYNC_STATUS, EVENT_SYNC_AUTH_REQUIRED,
    EVENT_SYNC_COURSE_UPDATED, EVENT_SYNC_FINISHED, EVENT_SYNC_PROGRESS, EVENT_SYNC_WARNING,
};

/// Sink receiving real-time sync lifecycle events from the engine and orchestrator.
///
/// Production wires `TauriEventSink` (`tauri::Emitter`); tests use `RecordingEventSink`.
pub trait SyncEventSink: Send + Sync {
    fn emit_progress(&self, event: SyncProgressEvent);
    fn emit_course_updated(&self, event: SyncCourseUpdatedEvent);
    fn emit_warning(&self, event: SyncWarningEvent);
    fn emit_auth_required(&self, event: SyncAuthRequiredEvent);
    fn emit_finished(&self, event: SyncFinishedEvent);
    fn emit_auto_sync_status(&self, _event: AutoSyncStatus) {}
}

/// Tauri v2 event sink forwarding sync events to the frontend via `tauri::Emitter`.
#[derive(Clone)]
pub struct TauriEventSink<R: Runtime = tauri::Wry> {
    app_handle: AppHandle<R>,
}

impl<R: Runtime> TauriEventSink<R> {
    pub fn new(app_handle: AppHandle<R>) -> Self {
        Self { app_handle }
    }
}

impl<R: Runtime> SyncEventSink for TauriEventSink<R> {
    fn emit_progress(&self, event: SyncProgressEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_SYNC_PROGRESS, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:progress event");
        }
    }

    fn emit_course_updated(&self, event: SyncCourseUpdatedEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_SYNC_COURSE_UPDATED, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:course_updated event");
        }
    }

    fn emit_warning(&self, event: SyncWarningEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_SYNC_WARNING, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:warning event");
        }
    }

    fn emit_auth_required(&self, event: SyncAuthRequiredEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_SYNC_AUTH_REQUIRED, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:auth_required event");
        }
    }

    fn emit_finished(&self, event: SyncFinishedEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_SYNC_FINISHED, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:finished event");
        }
    }

    fn emit_auto_sync_status(&self, event: AutoSyncStatus) {
        if let Err(err) = self.app_handle.emit(EVENT_AUTO_SYNC_STATUS, &event) {
            tracing::warn!(error = %err, "Failed to emit sync:auto_status event");
        }
    }
}

/// No-op event sink for CLI/headless callers that do not subscribe to events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopEventSink;

impl SyncEventSink for NoopEventSink {
    fn emit_progress(&self, _event: SyncProgressEvent) {}
    fn emit_course_updated(&self, _event: SyncCourseUpdatedEvent) {}
    fn emit_warning(&self, _event: SyncWarningEvent) {}
    fn emit_auth_required(&self, _event: SyncAuthRequiredEvent) {}
    fn emit_finished(&self, _event: SyncFinishedEvent) {}
}

/// Enumerated record of every event emitted to `RecordingEventSink` (for deterministic tests).
#[derive(Debug, Clone, PartialEq)]
pub enum RecordedSyncEvent {
    Progress(SyncProgressEvent),
    CourseUpdated(SyncCourseUpdatedEvent),
    Warning(SyncWarningEvent),
    AuthRequired(SyncAuthRequiredEvent),
    Finished(SyncFinishedEvent),
    AutoSyncStatus(AutoSyncStatus),
}

/// Thread-safe event recorder for unit and integration tests.
#[derive(Debug, Default)]
pub struct RecordingEventSink {
    events: Mutex<Vec<RecordedSyncEvent>>,
}

impl RecordingEventSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all_events(&self) -> Vec<RecordedSyncEvent> {
        self.events.lock().expect("events mutex poisoned").clone()
    }

    pub fn progress_events(&self) -> Vec<SyncProgressEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::Progress(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    pub fn course_updated_events(&self) -> Vec<SyncCourseUpdatedEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::CourseUpdated(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    pub fn warning_events(&self) -> Vec<SyncWarningEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::Warning(w) => Some(w),
                _ => None,
            })
            .collect()
    }

    pub fn auth_required_events(&self) -> Vec<SyncAuthRequiredEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::AuthRequired(a) => Some(a),
                _ => None,
            })
            .collect()
    }

    pub fn finished_events(&self) -> Vec<SyncFinishedEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::Finished(f) => Some(f),
                _ => None,
            })
            .collect()
    }

    pub fn auto_sync_status_events(&self) -> Vec<AutoSyncStatus> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedSyncEvent::AutoSyncStatus(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    pub fn clear(&self) {
        self.events.lock().expect("events mutex poisoned").clear();
    }
}

impl SyncEventSink for RecordingEventSink {
    fn emit_progress(&self, event: SyncProgressEvent) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::Progress(event));
    }

    fn emit_course_updated(&self, event: SyncCourseUpdatedEvent) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::CourseUpdated(event));
    }

    fn emit_warning(&self, event: SyncWarningEvent) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::Warning(event));
    }

    fn emit_auth_required(&self, event: SyncAuthRequiredEvent) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::AuthRequired(event));
    }

    fn emit_finished(&self, event: SyncFinishedEvent) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::Finished(event));
    }

    fn emit_auto_sync_status(&self, event: AutoSyncStatus) {
        self.events
            .lock()
            .expect("events mutex poisoned")
            .push(RecordedSyncEvent::AutoSyncStatus(event));
    }
}
