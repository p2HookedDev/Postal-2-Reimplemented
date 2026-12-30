use std::path::{Path, PathBuf};

pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        let temp = std::env::temp_dir();
        let pid = std::process::id();
        // Windows can reuse a process ID while the previous run's files still exist.
        for n in 0_u64.. {
            let path = temp.join(format!("p2-{name}-{pid}-{n}"));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => panic!("cannot create test directory {}: {err}", path.display()),
            }
        }
        unreachable!()
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
