use git2::Repository;
use anyhow::Result;
use std::path::Path;

/// Clones a repository from the given URL.
pub async fn clone_repo(url: &str, dest: &str) -> Result<()> {
    println!("Cloning {} to {:?}", url, dest);
    if Path::new(dest).exists() {
        println!("Repo already cloned at {dest}");
        return Ok(());
    }
    println!("Cloning {url} ...");
    Repository::clone(url, dest)?;
    println!("Done.");
    Ok(())
}
