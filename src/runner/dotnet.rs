//! Concrete [`TestClient`] implementation for .NET (`dotnet test` / `dotnet vstest`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{fs, io};

use tempfile::NamedTempFile;

use crate::error::{LazyTestError, Result};
use crate::runner::client::TestClient;

/// A test client that shells out to `dotnet` for build, restore, and test execution.
pub struct DotnetClient {
    /// Directory to run `dotnet restore`, `dotnet build`, and `dotnet test` from.
    run_dir: PathBuf,
    /// DLL paths for test discovery via `dotnet vstest` (one per test project).
    dll_paths: Vec<PathBuf>,
}

/// Parse `<TargetFramework>` from a `.csproj` file using simple string search.
fn parse_target_framework(csproj_path: &Path) -> Option<String> {
    let content = fs::read_to_string(csproj_path).ok()?;
    let start_tag = "<TargetFramework>";
    let end_tag = "</TargetFramework>";
    let start = content.find(start_tag)? + start_tag.len();
    let end = content[start..].find(end_tag)? + start;
    Some(content[start..end].trim().to_string())
}

/// Find a DLL by scanning `bin/Debug/*/name.dll` directories.
fn find_dll_by_glob(project_dir: &Path, project_name: &str) -> Option<PathBuf> {
    let debug_dir = project_dir.join("bin").join("Debug");
    let entries = fs::read_dir(&debug_dir).ok()?;
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            let candidate = entry.path().join(format!("{project_name}.dll"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Compute the expected DLL path for a `.csproj` file.
///
/// Tries to detect the target framework from the `.csproj` XML, then falls back
/// to globbing `bin/Debug/*/Name.dll`, and finally defaults to `net8.0`.
fn dll_path_for_csproj(csproj_path: &Path) -> PathBuf {
    let project_dir = csproj_path
        .parent()
        .expect("a .csproj should have a parent directory");
    let project_name = csproj_path
        .file_stem()
        .expect("csproj should have a file name")
        .to_string_lossy();

    if let Some(tfm) = parse_target_framework(csproj_path) {
        return project_dir
            .join("bin/Debug")
            .join(&tfm)
            .join(format!("{project_name}.dll"));
    }

    if let Some(dll) = find_dll_by_glob(project_dir, &project_name) {
        return dll;
    }

    // Best-effort fallback
    project_dir
        .join("bin/Debug/net8.0")
        .join(format!("{project_name}.dll"))
}

impl DotnetClient {
    /// Create a client for a single `.csproj` test project.
    pub fn from_project(csproj_path: &Path) -> Self {
        let run_dir = csproj_path
            .parent()
            .expect("a .csproj should have a parent directory")
            .to_path_buf();
        let dll_path = dll_path_for_csproj(csproj_path);
        Self {
            run_dir,
            dll_paths: vec![dll_path],
        }
    }

    /// Create a client for a solution with one or more test projects.
    ///
    /// Restore and build are run from the solution directory so that all
    /// projects are built together. Discovery is done per-DLL.
    pub fn from_solution(sln_path: &Path, test_csproj_paths: &[PathBuf]) -> Self {
        let run_dir = sln_path
            .parent()
            .expect("a .sln should have a parent directory")
            .to_path_buf();
        let dll_paths = test_csproj_paths
            .iter()
            .map(|p| dll_path_for_csproj(p))
            .collect();
        Self { run_dir, dll_paths }
    }

    fn restore(&self) -> io::Result<Output> {
        Command::new("dotnet")
            .arg("restore")
            .current_dir(&self.run_dir)
            .output()
    }

    fn build(&self) -> io::Result<Output> {
        Command::new("dotnet")
            .arg("build")
            .arg("-c")
            .arg("Debug")
            .current_dir(&self.run_dir)
            .output()
    }

    /// The directory used for `dotnet test` execution.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }
}

impl TestClient for DotnetClient {
    fn discover_tests(&self) -> Result<Vec<String>> {
        self.restore()?;
        self.build()?;

        let mut all_tests = Vec::new();

        for dll_path in &self.dll_paths {
            let tmp = NamedTempFile::new()?;
            let list_path = tmp.path().to_owned();
            let list_arg = {
                let mut s = OsString::from("/ListTestsTargetPath:");
                s.push(&list_path);
                s
            };

            let dll_str = dll_path.to_string_lossy();

            let Output { status, stderr, .. } = Command::new("dotnet")
                .arg("vstest")
                .arg(dll_str.as_ref())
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
            let names: Vec<String> = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            all_tests.extend(names);
        }

        Ok(all_tests)
    }

    fn run_tests(&self, filter: Option<&str>) -> Result<String> {
        let mut cmd = Command::new("dotnet");
        cmd.arg("test").current_dir(&self.run_dir);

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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parse_target_framework_net8() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(
            &csproj,
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
</Project>"#,
        )
        .unwrap();
        assert_eq!(parse_target_framework(&csproj), Some("net8.0".to_string()));
    }

    #[test]
    fn parse_target_framework_net6() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(
            &csproj,
            r#"<Project><PropertyGroup><TargetFramework>net6.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();
        assert_eq!(parse_target_framework(&csproj), Some("net6.0".to_string()));
    }

    #[test]
    fn parse_target_framework_missing() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(&csproj, "<Project/>").unwrap();
        assert_eq!(parse_target_framework(&csproj), None);
    }

    #[test]
    fn dll_path_uses_detected_framework() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.Test.csproj");
        fs::write(
            &csproj,
            r#"<Project><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.to_string_lossy().contains("net9.0"));
        assert!(dll.to_string_lossy().ends_with("MyApp.Test.dll"));
    }

    #[test]
    fn dll_path_falls_back_to_glob() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.Test.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        // Create a DLL in an unexpected framework dir
        let dll_dir = dir.path().join("bin/Debug/net7.0");
        fs::create_dir_all(&dll_dir).unwrap();
        fs::write(dll_dir.join("MyApp.Test.dll"), "fake").unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.exists());
        assert!(dll.to_string_lossy().contains("net7.0"));
    }

    #[test]
    fn dll_path_defaults_to_net8_when_nothing_found() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.to_string_lossy().contains("net8.0"));
        assert!(dll.to_string_lossy().ends_with("MyApp.dll"));
    }

    #[test]
    fn from_project_sets_run_dir() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("Test.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let client = DotnetClient::from_project(&csproj);
        assert_eq!(client.run_dir(), dir.path());
    }

    #[test]
    fn from_solution_sets_run_dir_to_sln_parent() {
        let dir = TempDir::new().unwrap();
        let sln = dir.path().join("MySolution.sln");
        fs::write(&sln, "").unwrap();

        let test_proj = dir.path().join("tests/My.Test/My.Test.csproj");
        fs::create_dir_all(test_proj.parent().unwrap()).unwrap();
        fs::write(
            &test_proj,
            r#"<Project><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();

        let client = DotnetClient::from_solution(&sln, &[test_proj]);
        assert_eq!(client.run_dir(), dir.path());
    }
}
