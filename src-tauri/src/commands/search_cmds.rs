use tauri::State;

use crate::error::LockerResult;
use crate::models::{SearchFilters, SearchResponse};
use crate::search::fts::search_query as fts_search_query;
use crate::AppState;

#[tauri::command]
pub async fn search_query(
    state: State<'_, AppState>,
    query: String,
    filters: Option<SearchFilters>,
) -> LockerResult<SearchResponse> {
    let db = state.database();
    fts_search_query(&db, &query, filters.as_ref())
}
