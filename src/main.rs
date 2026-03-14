// mod cli;
// mod core;
// mod sandbox;
// mod eval;
// mod api;

mod core;
mod cli;
mod db;
mod api;
mod sandbox;

use clap::{Parser, Subcommand};
use anyhow::Result;


#[derive(Parser)]
#[command(name = "repogym", about = "AI coding agent training environment")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Ingest { url: String, #[arg(short, long, default_value = "./repos")] dest: String },
    GenerateTasks { repo_path: String, repo_name: String },

    SaveTasks {
        repo_path: String,
        repo_name: String,
        #[arg(short, long, default_value = "repogym.db")]
        db: String,
    },
    SampleTask {
        #[arg(short, long, default_value = "repogym.db")]
        db: String,
    },
    RunTask {
        #[arg(long)]
        task_id: i64,
        #[arg(short, long, default_value = "repogym.db")]
        db: String,
    },
    CompareTask {
        #[arg(long)]
        task_id: i64,
        #[arg(short, long, default_value = "repogym.db")]
        db: String,
    },
    Serve {
        #[arg(short, long, default_value_t = 3000)]
        port: u16,
        #[arg(short, long, default_value = "repogym.db")]
        db: String,
    },
}


#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Ingest { url, dest } => {
            println!("Ingesting repo: {}", url);
            core::ingest::clone_repo(&url, &dest).await?;
        }
        Commands::GenerateTasks { repo_path, repo_name } => {
            println!("Generating tasks for repo: {}", repo_path);
            let tasks = core::commit::extract_tasks(&repo_path, &repo_name)?;
            println!("Generated {} tasks", tasks.len());
             println!("{}", serde_json::to_string_pretty(&tasks[..5.min(tasks.len())])?);
        }

        Commands::SaveTasks { repo_path, repo_name, db } => {
            let tasks = core::commit::extract_tasks(&repo_path, &repo_name)?;
            let pool = db::init_db(&db).await?;
            let count = db::insert_tasks(&pool, &tasks).await?;
            println!("Saved {count} tasks to {db}");
        }
        Commands::SampleTask { db } => {
            let pool = db::init_db(&db).await?;
            match db::sample_task(&pool, None).await? {
                Some(task) => println!("{}", serde_json::to_string_pretty(&task)?),
                None => println!("No tasks in database yet"),
            }
        }
        Commands::RunTask { task_id, db } => {
            let pool = db::init_db(&db).await?;
            let task = db::get_task(&pool, task_id).await?
                .ok_or_else(|| anyhow::anyhow!("Task {task_id} not found"))?;

            println!("Running task: {}", task.description);
            println!("Checking out commit: {}", task.base_commit);

            let result = sandbox::docker::run_task_in_sandbox(
                &format!("./repos/{}", task.repo),
                &task.base_commit,
                &task.fix_commit,
                None, // no patch yet — just baseline
                &task.test_command,
                Some(&task.files_modified),
            ).await?;

            println!("Exit code:     {}", result.exit_code);
            println!("Tests passed:  {}", result.tests_passed);
            println!("Tests failed:  {}", result.tests_failed);
            println!("Score:         {:.2}", result.score);

            if result.exit_code != 0 || result.tests_passed == 0 {
                println!("\n--- Sandbox Output ---");
                println!("{}", result.stdout);
                println!("----------------------");
            }
        }
        Commands::CompareTask { task_id, db } => {
            let pool = db::init_db(&db).await?;
            let task = db::get_task(&pool, task_id).await?
                .ok_or_else(|| anyhow::anyhow!("Task {task_id} not found"))?;

            let repo_path = format!("./repos/{}", task.repo);

            println!("=== BROKEN STATE (base_commit) ===");
            let broken = sandbox::docker::run_task_in_sandbox(
                &repo_path,
                &task.base_commit,
                &task.fix_commit,
                None,
                &task.test_command,
                Some(&task.files_modified),
            ).await?;
            println!("Score: {:.3}  ({} passed, {} failed)",
                broken.score, broken.tests_passed, broken.tests_failed);

            println!("\n=== FIXED STATE (fix_commit) ===");
            let fixed = sandbox::docker::run_task_in_sandbox(
                &repo_path,
                &task.fix_commit,
                &task.fix_commit,
                None,
                &task.test_command,
                Some(&task.files_modified),
            ).await?;
            println!("Score: {:.3}  ({} passed, {} failed)",
                fixed.score, fixed.tests_passed, fixed.tests_failed);

            let reward = fixed.score - broken.score;
            println!("\n=== REWARD SIGNAL ===");
            println!("Delta: {reward:+.3}");
            if reward > 0.0 {
                println!("A perfect patch would earn: +{reward:.3} reward");
            }
        }
        Commands::Serve { port, db } => {
            println!("Starting RepoGym server on port {}...", port);
            api::routes::serve(port, &db).await?;
        }
    }

    Ok(())
}
