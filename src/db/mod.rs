// Database module initialization
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use anyhow::Result;
use serde::{Deserialize, Serialize};
pub use crate::core::commit::Task;

pub async fn init_db(db_path: &str) -> Result<SqlitePool> {
    use sqlx::sqlite::SqliteConnectOptions;
    use std::str::FromStr;

    let opts = SqliteConnectOptions::from_str(db_path)
        .or_else(|_| SqliteConnectOptions::from_str(&format!("sqlite:{}", db_path)))?
        .create_if_missing(true);

    let pool = SqlitePoolOptions::new()
        .connect_with(opts).await?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS tasks (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            repo        TEXT NOT NULL,
            base_commit TEXT NOT NULL,
            fix_commit  TEXT NOT NULL,
            files       TEXT NOT NULL,
            task_type   TEXT NOT NULL,
            description TEXT NOT NULL,
            test_command TEXT NOT NULL,
            created_at  DATETIME DEFAULT CURRENT_TIMESTAMP      
        )"
    )   
    .execute(&pool)
    .await?;

    sqlx::query("CREATE TABLE IF NOT EXISTS submissions (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        agent_id   TEXT NOT NULL,
        task_id    INTEGER NOT NULL,
        score      REAL NOT NULL,
        delta      REAL NOT NULL,
        created_at DATETIME DEFAULT CURRENT_TIMESTAMP
    )").execute(&pool).await?;

    Ok(pool)
}

pub async fn insert_tasks(pool: &SqlitePool, tasks: &[Task]) -> Result<usize> {
    let mut count = 0;
    for task in tasks {
        let files = serde_json::to_string(&task.files_modified)?;
        let task_type = format!("{:?}", task.task_type);

        sqlx::query(
            "INSERT OR IGNORE INTO tasks
             (repo, base_commit, fix_commit, files, task_type, description, test_command)
             VALUES (?, ?, ?, ?, ?, ?, ?)"
        )
        .bind(&task.repo)
        .bind(&task.base_commit)
        .bind(&task.fix_commit)
        .bind(&files)
        .bind(&task_type)
        .bind(&task.description)
        .bind(&task.test_command)
        .execute(pool)
        .await?;

        count += 1;
    }
    Ok(count)
}

pub async fn sample_task(pool: &SqlitePool, repo: Option<&str>) -> Result<Option<Task>> {
    let row = match repo {
        Some(r) => sqlx::query_as::<_, (i64, String, String, String, String, String, String)>(
            "SELECT id, repo, base_commit, fix_commit, files, description, test_command
             FROM tasks WHERE repo = ? ORDER BY RANDOM() LIMIT 1"
        ).bind(r).fetch_optional(pool).await?,
        None => sqlx::query_as::<_, (i64, String, String, String, String, String, String)>(
            "SELECT id, repo, base_commit, fix_commit, files, description, test_command
             FROM tasks ORDER BY RANDOM() LIMIT 1"
        ).fetch_optional(pool).await?,
    };

    Ok(row.map(|(id, repo, base, fix, files, desc, test_cmd)| Task {
        id: Some(id),
        repo,
        base_commit: base,
        fix_commit: fix,
        files_modified: serde_json::from_str(&files).unwrap_or_default(),
        task_type: crate::core::commit::TaskType::BugFix,
        description: desc,
        test_command: test_cmd,
    }))
}

pub async fn get_task(pool: &SqlitePool, id: i64) -> Result<Option<Task>> {
    let row = sqlx::query_as::<_, (i64, String, String, String, String, String, String)>(
        "SELECT id, repo, base_commit, fix_commit, files, description, test_command
         FROM tasks WHERE id = ?"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|(id, repo, base, fix, files, desc, test_cmd)| Task {
        id: Some(id),
        repo,
        base_commit: base,
        fix_commit: fix,
        files_modified: serde_json::from_str(&files).unwrap_or_default(),
        task_type: crate::core::commit::TaskType::BugFix,
        description: desc,
        test_command: test_cmd,
    }))
}
pub async fn insert_submission(
    pool: &SqlitePool,
    agent_id: &str,
    task_id: i64,
    score: f64,
    delta: f64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO submissions (agent_id, task_id, score, delta) VALUES (?, ?, ?, ?)"
    )
    .bind(agent_id)
    .bind(task_id)
    .bind(score)
    .bind(delta)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct LeaderboardEntry {
    pub agent_id: String,
    pub avg_score: f64,
    pub submissions: i64,
}

pub async fn get_leaderboard(pool: &SqlitePool) -> Result<Vec<LeaderboardEntry>> {
    let rows = sqlx::query_as::<_, (String, f64, i64)>(
        "SELECT agent_id, AVG(score) as avg_score, COUNT(*) as submissions
         FROM submissions
         GROUP BY agent_id
         ORDER BY avg_score DESC
         LIMIT 20"
    )
    .fetch_all(pool)
    .await?;

    Ok(rows.into_iter().map(|(agent_id, avg_score, submissions)| {
        LeaderboardEntry { agent_id, avg_score, submissions }
    }).collect())
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub struct ActivityEntry {
    pub agent_id: String,
    pub task_id: i64,
    pub score: f64,
    pub delta: f64,
}

pub async fn get_recent_activity(pool: &SqlitePool) -> Result<Vec<ActivityEntry>> {
    let rows = sqlx::query_as::<_, ActivityEntry>(
        "SELECT agent_id, task_id, score, delta FROM submissions ORDER BY id DESC LIMIT 10"
    ).fetch_all(pool).await?;
    Ok(rows)
}

pub async fn get_task_by_id(pool: &SqlitePool, id: i64) -> Result<Option<Task>> {
    get_task(pool, id).await
}
