//! Exact canonical grants originate only from native picker/drop events.
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

#[derive(Default)]
pub struct FileGrants(Mutex<HashSet<PathBuf>>);

pub fn canonical_file(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Select an absolute file path without traversal.".into());
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| "That file could not be resolved.")?;
    if !canonical.is_file() {
        return Err("Select a regular file.".into());
    }
    Ok(canonical)
}

impl FileGrants {
    pub fn grant(&self, path: &Path) -> Result<PathBuf, String> {
        let canonical = canonical_file(path)?;
        self.0
            .lock()
            .map_err(|_| "File permissions unavailable.")?
            .insert(canonical.clone());
        Ok(canonical)
    }

    pub fn authorize(&self, path: &Path) -> Result<PathBuf, String> {
        let canonical = canonical_file(path)?;
        if !self
            .0
            .lock()
            .map_err(|_| "File permissions unavailable.")?
            .contains(&canonical)
        {
            return Err(
                "Choose this file in the native picker or drop it into FlagForge AI first.".into(),
            );
        }
        Ok(canonical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_grants_reject_other_files_and_traversal() {
        let root = std::env::temp_dir().join(format!("proofstack-grants-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let allowed = root.join("image.png");
        let denied = root.join("secret.txt");
        std::fs::write(&allowed, "image").unwrap();
        std::fs::write(&denied, "secret").unwrap();
        let grants = FileGrants::default();
        assert!(grants.authorize(&allowed).is_err());
        grants.grant(&allowed).unwrap();
        assert!(grants.authorize(&allowed).is_ok());
        assert!(grants.authorize(&denied).is_err());
        assert!(grants.authorize(&root.join("../secret.txt")).is_err());
        #[cfg(unix)]
        {
            let link = root.join("link.png");
            std::os::unix::fs::symlink(&allowed, &link).unwrap();
            assert!(grants.authorize(&link).is_ok());
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&denied, &link).unwrap();
            assert!(grants.authorize(&link).is_err());
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
