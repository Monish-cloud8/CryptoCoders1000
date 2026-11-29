//! Minimal test helpers so tests need no extra dependency.

use crate::store::now_millis;
use crate::task::{TaskRequest, TaskStatus};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A standalone request, for tests that need one without a whole workspace.
pub fn task_request(project_path: &str, prompt: &str, status: TaskStatus) -> TaskRequest {
    let now = now_millis();
    TaskRequest {
        id: format!("task-test-{}", COUNTER.fetch_add(1, Ordering::Relaxed)),
        project_path: project_path.to_string(),
        prompt: prompt.to_string(),
        created_at: now,
        updated_at: now,
        status,
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "proofstack-test-{}-{}-{}",
            label,
            std::process::id(),
            unique
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
