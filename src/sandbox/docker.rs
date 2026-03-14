use bollard::Docker;
use bollard::container::{
    CreateContainerOptions, Config, StartContainerOptions,
    WaitContainerOptions, LogsOptions,
};
use bollard::models::HostConfig;
use anyhow::Result;
use futures_util::stream::StreamExt;

pub struct SandboxResult {
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
    pub tests_passed: u32,
    pub tests_failed: u32,
    pub score: f64,
}

pub async fn run_task_in_sandbox(
    repo_path: &str,
    base_commit: &str,
    fix_commit: &str, // Add this to allow bringing tests forward
    patch: Option<&str>,
    test_command: &str,
    test_files: Option<&[String]>,
) -> Result<SandboxResult> {
    let docker = Docker::connect_with_local_defaults()?;

    // Docker needs absolute paths for volume mounts
    let abs_repo_path = std::fs::canonicalize(repo_path)
        .map_err(|e| anyhow::anyhow!("Cannot resolve repo path '{}': {}", repo_path, e))?;
    let abs_repo_str = abs_repo_path.to_string_lossy().to_string();

    let patch_mount;
    let (patch_cmd, checkout_fix_tests) = match patch {
        Some(p) if !p.is_empty() => {
            let patch_path = format!("/tmp/agent-{}.patch", uuid_simple());
            std::fs::write(&patch_path, p)?;
            patch_mount = format!("{}:/agent.patch", patch_path);
            ("git apply /agent.patch && ", String::new())
        }
        _ => {
            patch_mount = String::new();
            // In baseline/broken state, or if patch is empty, bring tests forward
            let mut checkout_cmd = String::new();
            if let Some(files) = test_files {
                let tests: Vec<&str> = files.iter().filter(|f| f.contains("test")).map(|f| f.as_str()).collect();
                if !tests.is_empty() {
                    checkout_cmd = format!("git checkout {} -- {} && ", fix_commit, tests.join(" "));
                }
            }
            ("", checkout_cmd)
        }
    };

    let focused_test_cmd = match test_files {
        Some(files) if !files.is_empty() => {
            let test_paths: Vec<&str> = files.iter()
                .filter(|f| f.contains("test"))
                .map(|f| f.as_str())
                .collect();
            if test_paths.is_empty() {
                format!("{test_command} --tb=no -q 2>&1")
            } else {
                format!("pytest {} --tb=no -q 2>&1", test_paths.join(" "))
            }
        }
        _ => format!("{test_command} --tb=no -q 2>&1"),
    };

    let full_cmd = format!(
        "git config --global --add safe.directory /workspace && \
         git reset --hard 2>&1 && \
         git clean -fd 2>&1 && \
         git checkout {base_commit} 2>&1 && \
         {checkout_fix_tests} \
         {patch_cmd} \
         pip install -e . -q 2>&1 | tail -3 && \
         {focused_test_cmd}"
    );

    println!("Container cmd: {full_cmd}");
    println!("Mounting: {abs_repo_str}");

    let mut binds = vec![format!("{abs_repo_str}:/workspace")];
    if !patch_mount.is_empty() {
        binds.push(patch_mount);
    }

    let host_config = HostConfig {
        binds: Some(binds),
        memory: Some(512 * 1024 * 1024),
        nano_cpus: Some(1_000_000_000),
        // remove network restriction for now so pip can install deps
        ..Default::default()
    };

    let container_name = format!("repogym-{}", uuid_simple());

    let container = docker.create_container(
        Some(CreateContainerOptions {
            name: container_name.clone(),
            ..Default::default()
        }),
        Config {
            image: Some("repogym-sandbox"),
            cmd: Some(vec!["bash", "-c", &full_cmd]),
            host_config: Some(host_config),
            ..Default::default()
        },
    ).await.map_err(|e| {
        println!("Error creating container: {}", e);
        e
    })?;

    println!("Container created: {}", container.id);

    docker.start_container(
        &container.id,
        None::<StartContainerOptions<String>>,
    ).await?;

    println!("Container started, waiting...");

    // wait with explicit timeout
    let mut wait_stream = docker.wait_container(
        &container.id,
        Some(WaitContainerOptions { condition: "not-running" }),
    );

    let exit_code = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        async {
            if let Some(result) = wait_stream.next().await {
                match result {
                    Ok(r) => r.status_code,
                    Err(e) => {
                        println!("Wait err: {:?}", e);
                        -1
                    }
                }
            } else {
                -1
            }
        }
    ).await.unwrap_or_else(|_| {
        println!("Container timed out after 120s");
        -1
    });

    println!("Container exited with code: {exit_code}");

    // collect logs
    let mut logs_stream = docker.logs(
        &container.id,
        Some(LogsOptions::<String> {
            stdout: true,
            stderr: true,
            ..Default::default()
        }),
    );

    let mut output = String::new();
    while let Some(chunk) = logs_stream.next().await {
        if let Ok(log) = chunk {
            output.push_str(&log.to_string());
        }
    }
    
    println!("==== STDOUT ====\n{}\n==== END STDOUT ====", output);

    // cleanup
    let _ = docker.remove_container(&container.id, None).await;

    let (passed, failed) = parse_pytest_output(&output);
    let total = passed + failed;
    let score = if total > 0 { passed as f64 / total as f64 } else { 0.0 };

    Ok(SandboxResult {
        exit_code,
        stdout: output,
        stderr: String::new(),
        tests_passed: passed,
        tests_failed: failed,
        score,
    })
}

fn parse_pytest_output(output: &str) -> (u32, u32) {
    // pytest summary line: "5 passed, 2 failed"
    for line in output.lines().rev() {
        let line = line.to_lowercase();
        if line.contains("passed") || line.contains("failed") || line.contains("error") {
            let passed = extract_number(&line, "passed");
            let failed = extract_number(&line, "failed")
                + extract_number(&line, "error");
            return (passed, failed);
        }
    }
    (0, 0)
}

fn extract_number(line: &str, keyword: &str) -> u32 {
    line.split_whitespace()
        .zip(line.split_whitespace().skip(1))
        .find(|(_, b)| b.contains(keyword))
        .and_then(|(a, _)| a.parse().ok())
        .unwrap_or(0)
}

fn uuid_simple() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap();
    format!("{:x}-{:x}", t.as_secs(), t.subsec_nanos())
}
