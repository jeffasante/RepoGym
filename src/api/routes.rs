use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::sync::Arc;
use crate::db::{self, Task};
use crate::sandbox;

struct AppState {
    pool: SqlitePool,
}

#[derive(Deserialize)]
pub struct TaskQuery {
    repo: Option<String>,
}

#[derive(Deserialize)]
pub struct SubmitRequest {
    task_id: i64,
    agent_id: String,
    patch: String,
}

#[derive(Serialize)]
pub struct SubmitResponse {
    score: f64,
    delta: f64,
    tests_passed: u32,
    tests_failed: u32,
}

/// Starts the Axum web server.
pub async fn serve(port: u16, db_path: &str) -> anyhow::Result<()> {
    let pool = db::init_db(db_path).await?;
    let state = Arc::new(AppState { pool });

    let app = Router::new()
        .route("/task", get(get_task))
        .route("/task/:id", get(get_task_by_id_handler))
        .route("/task/:id/diff", get(get_task_diff))
        .route("/stats", get(get_stats))
        .route("/submit", post(submit_patch))
        .route("/leaderboard", get(get_leaderboard))
        .route("/activity", get(get_activity))
        .fallback_service(tower_http::services::ServeDir::new("static"))
        .with_state(state);

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    println!("RepoGym listening on http://{}", addr);
    
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

async fn get_task(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<Task>, axum::http::StatusCode> {
    let task = db::sample_task(&state.pool, query.repo.as_deref()).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(axum::http::StatusCode::NOT_FOUND)?;
    
    Ok(Json(task))
}

async fn submit_patch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SubmitRequest>,
) -> Result<Json<SubmitResponse>, axum::http::StatusCode> {
    let task = db::get_task(&state.pool, req.task_id).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(axum::http::StatusCode::NOT_FOUND)?;

    let repo_path = format!("./repos/{}", task.repo);

    // 1. Run baseline (Broken State)
    let broken = sandbox::docker::run_task_in_sandbox(
        &repo_path,
        &task.base_commit,
        &task.fix_commit,
        None,
        &task.test_command,
        Some(&task.files_modified),
    ).await.map_err(|e| {
        println!("Error running baseline sandbox: {}", e);
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    })?;

    // 2. Run agent patch (Agent Attempt)
    let result = sandbox::docker::run_task_in_sandbox(
        &repo_path,
        &task.base_commit,
        &task.fix_commit,
        Some(&req.patch),
        &task.test_command,
        Some(&task.files_modified),
    ).await.map_err(|e| {
        println!("Error running agent sandbox: {}", e);
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let delta = result.score - broken.score;

    // 3. Store result in submissions table
    db::insert_submission(&state.pool, &req.agent_id, req.task_id, result.score, delta)
        .await.map_err(|e| {
            println!("Error inserting submission: {}", e);
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        })?;
    
    println!("Processed submission for task {} with score {}", req.task_id, result.score);
    
    Ok(Json(SubmitResponse {
        score: result.score,
        delta,
        tests_passed: result.tests_passed,
        tests_failed: result.tests_failed,
    }))
}

async fn get_leaderboard(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<db::LeaderboardEntry>>, axum::http::StatusCode> {
    let board = db::get_leaderboard(&state.pool).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(board))
}

async fn get_activity(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<db::ActivityEntry>>, axum::http::StatusCode> {
    let activity = db::get_recent_activity(&state.pool).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(activity))
}

async fn get_task_by_id_handler(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<Task>, axum::http::StatusCode> {
    let task = db::get_task(&state.pool, id).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(axum::http::StatusCode::NOT_FOUND)?;
    Ok(Json(task))
}

async fn get_task_diff(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<String, axum::http::StatusCode> {
    let task = db::get_task(&state.pool, id).await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(axum::http::StatusCode::NOT_FOUND)?;

    let repo_path = format!("./repos/{}", task.repo);
    let output = std::process::Command::new("git")
        .args(["diff", &task.base_commit, &task.fix_commit])
        .current_dir(&repo_path)
        .output()
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

async fn get_stats(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, axum::http::StatusCode> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tasks")
        .fetch_one(&state.pool)
        .await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;

    let delta: (Option<f64>,) = sqlx::query_as("SELECT AVG(delta) FROM submissions WHERE delta > 0")
        .fetch_one(&state.pool)
        .await
        .map_err(|_| axum::http::StatusCode::INTERNAL_SERVER_ERROR)?;
    
    Ok(Json(serde_json::json!({ 
        "total_tasks": count.0,
        "avg_reward": delta.0.unwrap_or(0.0)
    })))
}
