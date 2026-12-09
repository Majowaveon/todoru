use crate::db::{Database, DbError};
use crate::hub::EventHub;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::time::Duration;
use todoru_core::{CreateTodoRequest, SseEvent, SyncResponse, UpdateTodoRequest, UserProfile, now_ms};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::{Any, CorsLayer};

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub hub: EventHub,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: "invalid or missing bearer token".into(),
        }
    }
}

impl From<DbError> for ApiError {
    fn from(err: DbError) -> Self {
        let status = match &err {
            DbError::TodoNotFound(_) | DbError::UserNotFound(_) | DbError::TokenNotFound(_) => {
                StatusCode::NOT_FOUND
            }
            DbError::InvalidInput(_) | DbError::UserExists(_) => StatusCode::BAD_REQUEST,
            DbError::Sqlite(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self {
            status,
            message: err.to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

pub fn router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health", get(health))
        .route("/api/me", get(me))
        .route("/api/todos", get(list_todos).post(create_todo))
        .route("/api/todos/{id}", patch(update_todo).delete(delete_todo))
        .route("/api/events", get(events))
        .layer(cors)
        .with_state(state)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "service": "todoru" }))
}

fn require_auth(state: &AppState, headers: &HeaderMap) -> Result<UserProfile, ApiError> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(ApiError::unauthorized)?;

    state
        .db
        .authenticate_token(raw)?
        .ok_or_else(ApiError::unauthorized)
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<UserProfile>, ApiError> {
    let user = require_auth(&state, &headers)?;
    Ok(Json(user))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    since: Option<i64>,
    #[serde(default)]
    include_deleted: bool,
}

async fn list_todos(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<SyncResponse>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let items = state
        .db
        .list_todos(&user.user_id, query.since, query.include_deleted)?;
    Ok(Json(SyncResponse {
        items,
        server_time: now_ms(),
    }))
}

async fn create_todo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTodoRequest>,
) -> Result<(StatusCode, Json<todoru_core::TodoItem>), ApiError> {
    let user = require_auth(&state, &headers)?;
    let item = state.db.create_todo(&user.user_id, req)?;
    state
        .hub
        .publish(&user.user_id, SseEvent::Upsert { item: item.clone() });
    Ok((StatusCode::CREATED, Json(item)))
}

async fn update_todo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateTodoRequest>,
) -> Result<Json<todoru_core::TodoItem>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let item = state.db.update_todo(&user.user_id, &id, req)?;
    state
        .hub
        .publish(&user.user_id, SseEvent::Upsert { item: item.clone() });
    Ok(Json(item))
}

async fn delete_todo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let updated_at = state.db.delete_todo(&user.user_id, &id)?;
    state.hub.publish(
        &user.user_id,
        SseEvent::Delete {
            id: id.clone(),
            updated_at,
        },
    );
    Ok(Json(serde_json::json!({
        "id": id,
        "deleted": true,
        "updated_at": updated_at
    })))
}

async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let rx = state.hub.subscribe(&user.user_id);

    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(evt) => {
            let payload = serde_json::to_string(&evt).ok()?;
            Some(Ok(Event::default().event("todo").data(payload)))
        }
        Err(_) => {
            // Lagged: tell client to do a quick delta sync
            Some(Ok(Event::default().event("resync").data("{}")))
        }
    });

    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(25))
            .text("ping"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn multi_user_isolation_and_crud() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, tok_a) = db.create_user("mayuri", None, "pc").unwrap();
        let (_, _, tok_b) = db.create_user("okabe", None, "pc").unwrap();

        let app = router(AppState {
            db,
            hub: EventHub::new(),
        });

        // Create item for A
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok_a}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"buy juicy karaage","priority":2}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let created: todoru_core::TodoItem = serde_json::from_slice(&body).unwrap();
        assert_eq!(created.title, "buy juicy karaage");
        assert_eq!(created.priority, 2);

        // User B must see 0 items
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok_b}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let sync_b: SyncResponse = serde_json::from_slice(&body).unwrap();
        assert!(sync_b.items.is_empty());

        // User B cannot update User A's todo
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/todos/{}", created.id))
                    .header("authorization", format!("Bearer {tok_b}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"done":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // User A marks done
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/todos/{}", created.id))
                    .header("authorization", format!("Bearer {tok_a}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"done":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let updated: todoru_core::TodoItem = serde_json::from_slice(&body).unwrap();
        assert!(updated.done);

        // User A deletes
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/todos/{}", created.id))
                    .header("authorization", format!("Bearer {tok_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Default list excludes deleted
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok_a}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let sync_a: SyncResponse = serde_json::from_slice(&body).unwrap();
        assert!(sync_a.items.is_empty());
    }
}
