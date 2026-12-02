use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Runtime};

use crate::models::{
    NotebookExportFinishedEvent, NotebookExportRunSnapshot, EVENT_NOTEBOOK_EXPORT_FINISHED,
    EVENT_NOTEBOOK_EXPORT_PROGRESS,
};

/// Sink receiving real-time Gemini Notebook export lifecycle events from `NotebookExportManager`.
///
/// Production wires `TauriNotebookEventSink` (`tauri::Emitter`); headless callers use
/// `NoopNotebookEventSink`; tests use `RecordingNotebookEventSink`.
pub trait NotebookEventSink: Send + Sync {
    fn emit_progress(&self, event: NotebookExportRunSnapshot);
    fn emit_finished(&self, event: NotebookExportFinishedEvent);
}

/// Tauri v2 event sink forwarding Gemini Notebook export events to the frontend via `tauri::Emitter`.
#[derive(Clone)]
pub struct TauriNotebookEventSink<R: Runtime = tauri::Wry> {
    app_handle: AppHandle<R>,
}

impl<R: Runtime> TauriNotebookEventSink<R> {
    pub fn new(app_handle: AppHandle<R>) -> Self {
        Self { app_handle }
    }
}

impl<R: Runtime> NotebookEventSink for TauriNotebookEventSink<R> {
    fn emit_progress(&self, event: NotebookExportRunSnapshot) {
        if let Err(err) = self.app_handle.emit(EVENT_NOTEBOOK_EXPORT_PROGRESS, &event) {
            tracing::warn!(error = %err, "Failed to emit notebook_export:progress event");
        }
    }

    fn emit_finished(&self, event: NotebookExportFinishedEvent) {
        if let Err(err) = self.app_handle.emit(EVENT_NOTEBOOK_EXPORT_FINISHED, &event) {
            tracing::warn!(error = %err, "Failed to emit notebook_export:finished event");
        }
    }
}

/// No-op event sink for headless callers and test AppState instances that do not subscribe to events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopNotebookEventSink;

impl NotebookEventSink for NoopNotebookEventSink {
    fn emit_progress(&self, _event: NotebookExportRunSnapshot) {}
    fn emit_finished(&self, _event: NotebookExportFinishedEvent) {}
}

/// Enumerated record of every event emitted to `RecordingNotebookEventSink` (for deterministic tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedNotebookEvent {
    Progress(NotebookExportRunSnapshot),
    Finished(NotebookExportFinishedEvent),
}

/// Thread-safe event recorder for unit and integration tests.
#[derive(Debug, Default)]
pub struct RecordingNotebookEventSink {
    events: Mutex<Vec<RecordedNotebookEvent>>,
}

impl RecordingNotebookEventSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all_events(&self) -> Vec<RecordedNotebookEvent> {
        self.events
            .lock()
            .expect("notebook events mutex poisoned")
            .clone()
    }

    pub fn progress_events(&self) -> Vec<NotebookExportRunSnapshot> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedNotebookEvent::Progress(p) => Some(p),
                RecordedNotebookEvent::Finished(_) => None,
            })
            .collect()
    }

    pub fn finished_events(&self) -> Vec<NotebookExportFinishedEvent> {
        self.all_events()
            .into_iter()
            .filter_map(|e| match e {
                RecordedNotebookEvent::Finished(f) => Some(f),
                RecordedNotebookEvent::Progress(_) => None,
            })
            .collect()
    }

    pub fn clear(&self) {
        self.events
            .lock()
            .expect("notebook events mutex poisoned")
            .clear();
    }
}

impl NotebookEventSink for RecordingNotebookEventSink {
    fn emit_progress(&self, event: NotebookExportRunSnapshot) {
        self.events
            .lock()
            .expect("notebook events mutex poisoned")
            .push(RecordedNotebookEvent::Progress(event));
    }

    fn emit_finished(&self, event: NotebookExportFinishedEvent) {
        self.events
            .lock()
            .expect("notebook events mutex poisoned")
            .push(RecordedNotebookEvent::Finished(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{NotebookDeliveryMode, NotebookExportRunStatus};

    #[test]
    fn recording_sink_captures_and_filters_events() {
        let sink = RecordingNotebookEventSink::new();

        let snap = NotebookExportRunSnapshot {
            run_id: Some("run-1".into()),
            course_id: Some(101),
            delivery_mode: Some(NotebookDeliveryMode::GeminiApi),
            notebook_title: Some("CS 101".into()),
            status: NotebookExportRunStatus::Uploading,
            sources_done: 1,
            sources_total: 3,
            active_source_label: Some("Lecture 01.pdf".into()),
            ..NotebookExportRunSnapshot::idle()
        };
        let fin = NotebookExportFinishedEvent {
            run_id: "run-1".into(),
            course_id: 101,
            delivery_mode: NotebookDeliveryMode::GeminiApi,
            status: NotebookExportRunStatus::Completed,
            notebook_record_ids: vec!["nb-1".into()],
            web_urls: vec!["https://notebook.google.com/notebook/remote-1".into()],
            local_pack_paths: vec![],
            sources_uploaded: 3,
            sources_failed: 0,
            failed_sources: vec![],
            error_code: None,
            error_message: None,
        };

        sink.emit_progress(snap.clone());
        sink.emit_finished(fin.clone());

        assert_eq!(sink.all_events().len(), 2);
        assert_eq!(sink.progress_events(), vec![snap]);
        assert_eq!(sink.finished_events(), vec![fin]);

        sink.clear();
        assert!(sink.all_events().is_empty());
    }

    #[test]
    fn noop_sink_accepts_events_without_panicking() {
        let sink = NoopNotebookEventSink;
        sink.emit_progress(NotebookExportRunSnapshot::idle());
        sink.emit_finished(NotebookExportFinishedEvent {
            run_id: "run-noop".into(),
            course_id: 1,
            delivery_mode: NotebookDeliveryMode::LocalPack,
            status: NotebookExportRunStatus::Completed,
            notebook_record_ids: vec![],
            web_urls: vec![],
            local_pack_paths: vec![],
            sources_uploaded: 0,
            sources_failed: 0,
            failed_sources: vec![],
            error_code: None,
            error_message: None,
        });
    }
}
