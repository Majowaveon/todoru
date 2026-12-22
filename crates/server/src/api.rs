use crate::db::{Database, DbError};
use crate::hub::EventHub;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use todoru_core::{
    BootstrapRequest, BootstrapResponse, CreatePageRequest, CreateTodoRequest, PageItem, SseEvent,
    SyncResponse, UpdatePageRequest, UpdateTodoRequest, UserProfile, new_id, now_ms,
};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::{Any, CorsLayer};

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub hub: EventHub,
    pub bootstrap_limiter: Arc<Mutex<HashMap<String, Vec<Instant>>>>,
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
            DbError::TodoNotFound(_)
            | DbError::PageNotFound(_)
            | DbError::UserNotFound(_)
            | DbError::TokenNotFound(_) => StatusCode::NOT_FOUND,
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
        .route("/api/bootstrap", post(bootstrap))
        .route("/api/me", get(me))
        .route("/api/todos", get(list_todos).post(create_todo))
        .route("/api/todos/{id}", patch(update_todo).delete(delete_todo))
        .route("/api/pages", get(list_pages).post(create_page))
        .route("/api/pages/{id}", patch(update_page).delete(delete_page))
        .route("/api/events", get(events))
        .layer(cors)
        .with_state(state)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "service": "todoru" }))
}

async fn bootstrap(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<BootstrapRequest>>,
) -> Result<(StatusCode, Json<BootstrapResponse>), ApiError> {
    // Simple per-IP rate limit: max 12 fresh accounts per hour
    let ip_key = headers
        .get("x-real-ip")
        .or_else(|| headers.get("x-forwarded-for"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("local").trim().to_string())
        .unwrap_or_else(|| "local".to_string());

    {
        let mut map = state.bootstrap_limiter.lock().expect("limiter lock");
        let now = Instant::now();
        let entry = map.entry(ip_key).or_default();
        entry.retain(|t| now.duration_since(*t) < Duration::from_secs(3600));
        if entry.len() >= 12 {
            return Err(ApiError {
                status: StatusCode::TOO_MANY_REQUESTS,
                message: "too many bootstrap requests, try again later".into(),
            });
        }
        entry.push(now);
    }

    let label = body
        .and_then(|b| b.0.label)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "auto".to_string());
    let short_id: String = new_id().chars().filter(|c| *c != '-').rev().take(8).collect();
    let username = format!("u_{short_id}");
    let (user_id, _token_id, raw_token) = state.db.create_user(&username, None, &label)?;

    Ok((
        StatusCode::CREATED,
        Json(BootstrapResponse {
            user_id,
            name: username,
            token: raw_token,
        }),
    ))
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
    let pages = state
        .db
        .list_pages(&user.user_id, query.since, query.include_deleted)?;
    Ok(Json(SyncResponse {
        items,
        pages,
        server_time: now_ms(),
    }))
}

async fn list_pages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<Vec<PageItem>>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let pages = state
        .db
        .list_pages(&user.user_id, query.since, query.include_deleted)?;
    Ok(Json(pages))
}

async fn create_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreatePageRequest>,
) -> Result<(StatusCode, Json<PageItem>), ApiError> {
    let user = require_auth(&state, &headers)?;
    let page = state.db.create_page(&user.user_id, req)?;
    state
        .hub
        .publish(&user.user_id, SseEvent::PageUpsert { page: page.clone() });
    Ok((StatusCode::CREATED, Json(page)))
}

async fn update_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdatePageRequest>,
) -> Result<Json<PageItem>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let page = state.db.update_page(&user.user_id, &id, req)?;
    state
        .hub
        .publish(&user.user_id, SseEvent::PageUpsert { page: page.clone() });
    Ok(Json(page))
}

#[derive(Debug, Deserialize)]
struct DeletePageQuery {
    #[serde(default)]
    mode: Option<String>,
}

async fn delete_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<DeletePageQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let delete_todos = query.mode.as_deref() == Some("delete_todos");
    let (updated_at, moved_todos, deleted_todo_ids) =
        state.db.delete_page(&user.user_id, &id, delete_todos)?;
    state.hub.publish(
        &user.user_id,
        SseEvent::PageDelete {
            id: id.clone(),
            updated_at,
        },
    );
    for item in moved_todos {
        state
            .hub
            .publish(&user.user_id, SseEvent::Upsert { item });
    }
    for tid in deleted_todo_ids {
        state.hub.publish(
            &user.user_id,
            SseEvent::Delete {
                id: tid,
                updated_at,
            },
        );
    }
    Ok(Json(serde_json::json!({
        "id": id,
        "deleted": true,
        "delete_todos": delete_todos,
        "updated_at": updated_at
    })))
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
    let (item, cascaded) = state.db.update_todo(&user.user_id, &id, req)?;
    state
        .hub
        .publish(&user.user_id, SseEvent::Upsert { item: item.clone() });
    for child in cascaded {
        state
            .hub
            .publish(&user.user_id, SseEvent::Upsert { item: child });
    }
    Ok(Json(item))
}

async fn delete_todo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = require_auth(&state, &headers)?;
    let (updated_at, child_ids) = state.db.delete_todo(&user.user_id, &id)?;
    state.hub.publish(
        &user.user_id,
        SseEvent::Delete {
            id: id.clone(),
            updated_at,
        },
    );
    for cid in child_ids {
        state.hub.publish(
            &user.user_id,
            SseEvent::Delete {
                id: cid,
                updated_at,
            },
        );
    }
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
            bootstrap_limiter: Arc::new(Mutex::new(HashMap::new())),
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

    #[tokio::test]
    async fn single_level_subtodos_and_cascade_delete() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, tok) = db.create_user("kurisu", None, "pc").unwrap();
        let app = router(AppState {
            db,
            hub: EventHub::new(),
            bootstrap_limiter: Arc::new(Mutex::new(HashMap::new())),
        });

        // Create parent todo
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Thesis project"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let parent: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(parent.parent_id, None);

        // Create child todo
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"title":"Run baseline","parent_id":"{}"}}"#,
                        parent.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        let child: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));

        // Attempting a grandchild flattens to top-level parent
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"title":"Nested attempt","parent_id":"{}"}}"#,
                        child.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        let grandchild: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(grandchild.parent_id.as_deref(), Some(parent.id.as_str()));

        // Deleting parent soft-deletes children too
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/todos/{}", parent.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(sync.items.is_empty());
    }

    #[tokio::test]
    async fn pages_crud_cascade_and_delete_modes() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, tok) = db.create_user("daru", None, "pc").unwrap();
        let app = router(AppState {
            db,
            hub: EventHub::new(),
            bootstrap_limiter: Arc::new(Mutex::new(HashMap::new())),
        });

        // Create two pages: 工作, 生活
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"工作"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        let work: PageItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(work.name, "工作");

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"生活"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let life: PageItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();

        // Create parent + child in default, then move parent to 工作 -> child follows
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Ship v2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let parent: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"title":"Write tests","parent_id":"{}"}}"#,
                        parent.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        let child: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(child.page_id, None);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/todos/{}", parent.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(r#"{{"page_id":"{}"}}"#, work.id)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Verify both parent and child moved to 工作, and pages are returned in SyncResponse
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(sync.pages.len(), 2);
        assert!(sync.items.iter().all(|t| t.page_id.as_deref() == Some(work.id.as_str())));

        // Delete 工作 with mode=move_to_default -> items return to page_id=None
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/pages/{}?mode=move_to_default", work.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(sync.pages.len(), 1);
        assert_eq!(sync.items.len(), 2);
        assert!(sync.items.iter().all(|t| t.page_id.is_none()));

        // Create item in 生活, then delete 生活 with mode=delete_todos -> item deleted
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"title":"Buy groceries","page_id":"{}"}}"#,
                        life.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/pages/{}?mode=delete_todos", life.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(sync.pages.is_empty());
        assert_eq!(sync.items.len(), 2); // only the 2 moved-to-default items remain
    }

    #[tokio::test]
    async fn delete_parent_cascades_and_restore_recovers_full_tree() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, tok) = db.create_user("charlie", None, "pc").unwrap();
        let app = router(AppState {
            db,
            hub: EventHub::new(),
            bootstrap_limiter: Arc::new(Mutex::new(HashMap::new())),
        });

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"title":"Parent project"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let parent: todoru_core::TodoItem =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();

        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"title":"Child task","parent_id":"{}"}}"#,
                        parent.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();

        // Soft-delete parent (cascades to child)
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/todos/{}", parent.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Verify visible list is empty
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(sync.items.is_empty());

        // Restore parent via PATCH deleted=false -> restores BOTH parent and child
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(format!("/api/todos/{}", parent.id))
                    .header("authorization", format!("Bearer {tok}"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"deleted":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/todos")
                    .header("authorization", format!("Bearer {tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let sync: SyncResponse =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(sync.items.len(), 2);
        assert!(sync.items.iter().all(|t| !t.deleted));
    }
}
