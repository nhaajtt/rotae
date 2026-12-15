//! A scratch folder for a test that is removed when the test ends, also when an assertion fails.

use std::path::{Path, PathBuf};

pub struct TestDir(PathBuf);

impl TestDir {
    /// A new empty folder `rotae-test-<name>-<process id>` in the temporary folder.
    pub fn new(name: &str) -> TestDir {
        let p = std::env::temp_dir().join(format!("rotae-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TestDir(p)
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One data folder for tests that need add-ons: it keeps what was downloaded between runs (the downloads
/// are checked against their pinned SHA-256 by the app's own installer), and the app finds it through
/// ROTAE_DATA_DIR like a test copy of the app would.
pub fn cache_home() -> &'static Path {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let h = std::env::temp_dir().join("rotae-test-cache");
        std::fs::create_dir_all(&h).unwrap();
        std::env::set_var("ROTAE_DATA_DIR", &h);
        h
    })
}

/// Installs an add-on into the cache folder when it is not there yet.
pub fn need_add_on(id: &str, file: Option<&str>) {
    cache_home();
    // tests run side by side: one installs, the others wait for it instead of being told "already downloading"
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let have = crate::engines::addons::tool_path(id).is_some() && file.is_none_or(|f| crate::engines::addons::tool_file(id, f).is_some());
    if !have {
        crate::engines::addons::install_tool(id).unwrap_or_else(|e| panic!("add-on {id} could not be installed for the test: {e}"));
    }
}
