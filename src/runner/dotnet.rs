//! Concrete [`TestClient`] implementation for .NET (`dotnet test` / `dotnet vstest`).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::{fs, io};

use shellexpand::tilde;
use tempfile::NamedTempFile;

use crate::error::{LazyTestError, Result};
use crate::runner::client::TestClient;

/// A test client that shells out to `dotnet` for build, restore, and test execution.
pub struct DotnetClient {
    root_path: PathBuf,
    dll_path: PathBuf,
}

impl DotnetClient {
    /// Create a new `DotnetClient` from a `.csproj` path (tilde-expanded).
    pub fn new(root_path_str: &str) -> Self {
        let csproj_path = PathBuf::from(tilde(root_path_str).as_ref());

        let root_path: PathBuf = csproj_path
            .parent()
            .expect("a .csproj should have a parent directory")
            .to_path_buf();

        let project_name = csproj_path
            .file_stem()
            .expect("no file name")
            .to_string_lossy();

        let dll_path = root_path
            .join("bin/Debug/net8.0")
            .join(format!("{project_name}.dll"));

        Self {
            root_path,
            dll_path,
        }
    }

    fn restore(&self) -> io::Result<Output> {
        Command::new("dotnet")
            .arg("restore")
            .current_dir(&self.root_path)
            .output()
    }

    fn build(&self) -> io::Result<Output> {
        Command::new("dotnet")
            .arg("build")
            .arg("-c Debug")
            .current_dir(&self.root_path)
            .output()
    }
}

impl TestClient for DotnetClient {
    fn discover_tests(&self) -> Result<Vec<String>> {
        self.restore()?;
        self.build()?;

        let tmp = NamedTempFile::new()?;
        let list_path = tmp.path().to_owned();
        let list_arg = {
            let mut s = OsString::from("/ListTestsTargetPath:");
            s.push(&list_path);
            s
        };

        let Output { status, stderr, .. } = Command::new("dotnet")
            .arg("vstest")
            .arg(self.dll_path.to_str().unwrap())
            .arg("/ListFullyQualifiedTests")
            .arg(list_arg)
            .output()?;

        if !status.success() {
            let stderr_as_str = String::from_utf8_lossy(&stderr);
            return Err(LazyTestError::DotnetFailed {
                message: format!("dotnet vstest exited with {status}\n{stderr_as_str}"),
            });
        }

        let content = fs::read_to_string(&list_path)?;
        let fully_qualified_test_names = content
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();

        Ok(fully_qualified_test_names)
    }

    fn run_tests(&self, filter: Option<&str>) -> Result<String> {
        let mut cmd = Command::new("dotnet");
        cmd.arg("test").current_dir(&self.root_path);

        if let Some(f) = filter {
            cmd.arg("--filter").arg(f);
        }

        let output = cmd.output()?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        if !output.status.success() {
            // Tests failing is not an error — the output still has results.
            // Only return an error if dotnet itself crashed.
            if stderr.contains("Build FAILED") {
                return Err(LazyTestError::DotnetFailed {
                    message: format!("Build failed:\n{stderr}"),
                });
            }
        }

        Ok(format!("{stdout}\n{stderr}"))
    }
}
