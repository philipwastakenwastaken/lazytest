//! Auto-detection of .sln and .csproj files from the working directory.
//!
//! Walks up the directory tree from the starting directory looking for
//! `.sln` or `.csproj` files, then extracts test project information.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{LazyTestError, Result};

/// Information about a discovered test project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectInfo {
    /// A solution file with extracted test project paths.
    Solution {
        /// Path to the .sln file.
        path: PathBuf,
        /// Absolute paths to test .csproj files within the solution.
        test_projects: Vec<PathBuf>,
    },
    /// A standalone .csproj file.
    Project {
        /// Path to the .csproj file.
        csproj_path: PathBuf,
    },
}

/// Walk up from `start_dir` looking for `.sln` or `.csproj` files.
///
/// Prefers `.sln` over `.csproj` at the same directory level. When a `.sln`
/// is found, extracts project references that contain "Test" in their name.
pub fn discover_project(start_dir: &Path) -> Result<ProjectInfo> {
    let mut dir = start_dir.to_path_buf();

    loop {
        // Try .sln first
        if let Some(sln_path) = find_file_with_extension(&dir, "sln")? {
            let test_projects = parse_sln_for_test_projects(&sln_path)?;
            if !test_projects.is_empty() {
                return Ok(ProjectInfo::Solution {
                    path: sln_path,
                    test_projects,
                });
            }
        }

        // Try .csproj
        if let Some(csproj_path) = find_file_with_extension(&dir, "csproj")? {
            return Ok(ProjectInfo::Project { csproj_path });
        }

        // Move up
        if !dir.pop() {
            break;
        }
    }

    Err(LazyTestError::NoProjectFound(format!(
        "no .sln or .csproj found above {}",
        start_dir.display()
    )))
}

/// Find the first file with the given extension in `dir`.
fn find_file_with_extension(dir: &Path, ext: &str) -> Result<Option<PathBuf>> {
    let entries = fs::read_dir(dir)?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            if let Some(e) = path.extension() {
                if e == ext {
                    return Ok(Some(path));
                }
            }
        }
    }
    Ok(None)
}

/// Parse a `.sln` file and extract paths to test projects.
///
/// Looks for lines matching the pattern:
/// `Project("{...}") = "Name", "relative/path/Name.csproj", "{...}"`
/// and filters for names containing "Test" (case-insensitive).
fn parse_sln_for_test_projects(sln_path: &Path) -> Result<Vec<PathBuf>> {
    let content = fs::read_to_string(sln_path)?;
    let sln_dir = sln_path
        .parent()
        .expect("sln file should have a parent directory");

    let mut projects = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("Project(") {
            continue;
        }

        // Extract the parts between quotes
        let parts: Vec<&str> = trimmed.split('"').collect();
        // Expected: Project("{guid}") = "Name", "Path", "{guid}"
        // parts indices (0-indexed): 1=guid, 3=name, 5=path, 7=guid
        if parts.len() < 6 {
            continue;
        }

        let name = parts[3];
        // Normalize Windows backslashes to forward slashes for cross-platform compatibility.
        // .sln files always use `\` regardless of the OS they were created on.
        let relative_path = parts[5].replace('\\', "/");

        if name.to_lowercase().contains("test") && relative_path.ends_with(".csproj") {
            let abs_path = sln_dir.join(&relative_path);
            if abs_path.exists() {
                projects.push(abs_path);
            } else {
                // Still include it — it might exist after restore/build
                projects.push(abs_path);
            }
        }
    }

    Ok(projects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn discover_csproj_in_current_dir() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyProject.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Project { csproj_path } = result {
            assert_eq!(csproj_path, csproj);
        } else {
            panic!("expected Project variant");
        }
    }

    #[test]
    fn discover_csproj_in_parent_dir() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyProject.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let child = dir.path().join("subdir");
        fs::create_dir(&child).unwrap();

        let result = discover_project(&child).unwrap();
        if let ProjectInfo::Project { csproj_path } = result {
            assert_eq!(csproj_path, csproj);
        } else {
            panic!("expected Project variant");
        }
    }

    #[test]
    fn discover_sln_with_test_projects() {
        let dir = TempDir::new().unwrap();

        // Create a .sln file with project references
        let sln_content = r#"
Microsoft Visual Studio Solution File
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "MyApp", "src\MyApp\MyApp.csproj", "{GUID1}"
EndProject
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "MyApp.Test", "tests\MyApp.Test\MyApp.Test.csproj", "{GUID2}"
EndProject
"#;
        let sln_path = dir.path().join("MyApp.sln");
        fs::write(&sln_path, sln_content).unwrap();

        // Create the test project directory and file
        let test_proj_dir = dir.path().join("tests").join("MyApp.Test");
        fs::create_dir_all(&test_proj_dir).unwrap();
        let test_csproj = test_proj_dir.join("MyApp.Test.csproj");
        fs::write(&test_csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Solution {
            path,
            test_projects,
        } = result
        {
            assert_eq!(path, sln_path);
            assert_eq!(test_projects.len(), 1);
            assert!(
                test_projects[0]
                    .to_string_lossy()
                    .contains("MyApp.Test.csproj")
            );
        } else {
            panic!("expected Solution variant");
        }
    }

    #[test]
    fn sln_with_test_projects_is_preferred_over_csproj_in_same_dir() {
        let dir = TempDir::new().unwrap();

        let sln_content = r#"
Project("{FAE04EC0}") = "MyApp.Test", "tests\MyApp.Test\MyApp.Test.csproj", "{GUID1}"
EndProject
"#;
        let sln_path = dir.path().join("MyApp.sln");
        fs::write(&sln_path, sln_content).unwrap();

        let csproj = dir.path().join("Fallback.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let test_proj_dir = dir.path().join("tests").join("MyApp.Test");
        fs::create_dir_all(&test_proj_dir).unwrap();
        let test_csproj = test_proj_dir.join("MyApp.Test.csproj");
        fs::write(&test_csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Solution {
            path,
            test_projects,
        } = result
        {
            assert_eq!(path, sln_path);
            assert_eq!(test_projects, vec![test_csproj]);
        } else {
            panic!("expected Solution variant to be preferred over csproj");
        }
    }

    #[test]
    fn discover_nothing_returns_error() {
        let dir = TempDir::new().unwrap();
        let child = dir.path().join("empty");
        fs::create_dir(&child).unwrap();

        let result = discover_project(&child);
        assert!(result.is_err());
    }

    #[test]
    fn sln_without_test_projects_falls_through_to_csproj() {
        let dir = TempDir::new().unwrap();

        let sln_content = r#"
Project("{FAE04EC0}") = "MyApp", "src\MyApp\MyApp.csproj", "{GUID1}"
EndProject
"#;
        fs::write(dir.path().join("MyApp.sln"), sln_content).unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Project { csproj_path } = result {
            assert_eq!(csproj_path, csproj);
        } else {
            panic!("expected Project variant (sln had no test projects)");
        }
    }

    #[test]
    fn sln_backslash_paths_are_normalized() {
        let dir = TempDir::new().unwrap();

        // .sln uses Windows backslashes
        let sln_content = r#"
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Hub.Api.Test", "src\apps\Hub\Hub.Api.Test\Hub.Api.Test.csproj", "{GUID1}"
EndProject
"#;
        let sln_path = dir.path().join("Hub.sln");
        fs::write(&sln_path, sln_content).unwrap();

        // Create the directory structure with forward slashes (as it exists on disk)
        let test_proj_dir = dir.path().join("src/apps/Hub/Hub.Api.Test");
        fs::create_dir_all(&test_proj_dir).unwrap();
        let test_csproj = test_proj_dir.join("Hub.Api.Test.csproj");
        fs::write(&test_csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Solution { test_projects, .. } = result {
            assert_eq!(test_projects.len(), 1);
            // The path should resolve to the real file, not contain backslashes
            assert!(
                test_projects[0].exists(),
                "normalized path should exist on disk"
            );
            assert!(
                !test_projects[0].to_string_lossy().contains('\\'),
                "path should not contain backslashes: {}",
                test_projects[0].display()
            );
        } else {
            panic!("expected Solution variant");
        }
    }

    #[test]
    fn sln_forward_slash_paths_pass_through() {
        let dir = TempDir::new().unwrap();

        // .sln already uses forward slashes
        let sln_content = r#"
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "MyApp.Test", "tests/MyApp.Test/MyApp.Test.csproj", "{GUID1}"
EndProject
"#;
        let sln_path = dir.path().join("MyApp.sln");
        fs::write(&sln_path, sln_content).unwrap();

        let test_proj_dir = dir.path().join("tests/MyApp.Test");
        fs::create_dir_all(&test_proj_dir).unwrap();
        let test_csproj = test_proj_dir.join("MyApp.Test.csproj");
        fs::write(&test_csproj, "<Project/>").unwrap();

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Solution { test_projects, .. } = result {
            assert_eq!(test_projects.len(), 1);
            assert!(test_projects[0].exists());
        } else {
            panic!("expected Solution variant");
        }
    }

    #[test]
    fn sln_discovers_multiple_test_projects() {
        let dir = TempDir::new().unwrap();

        let sln_content = r#"
Project("{FAE04EC0}") = "Core", "src\Core\Core.csproj", "{GUID0}"
EndProject
Project("{FAE04EC0}") = "Core.Test", "tests\Core.Test\Core.Test.csproj", "{GUID1}"
EndProject
Project("{FAE04EC0}") = "Api.Test", "tests\Api.Test\Api.Test.csproj", "{GUID2}"
EndProject
Project("{FAE04EC0}") = "Integration.Tests", "tests\Integration.Tests\Integration.Tests.csproj", "{GUID3}"
EndProject
"#;
        let sln_path = dir.path().join("MySolution.sln");
        fs::write(&sln_path, sln_content).unwrap();

        // Create all three test projects
        for name in &["Core.Test", "Api.Test", "Integration.Tests"] {
            let proj_dir = dir.path().join("tests").join(name);
            fs::create_dir_all(&proj_dir).unwrap();
            fs::write(proj_dir.join(format!("{name}.csproj")), "<Project/>").unwrap();
        }

        let result = discover_project(dir.path()).unwrap();
        if let ProjectInfo::Solution { test_projects, .. } = result {
            assert_eq!(test_projects.len(), 3);
            for proj in &test_projects {
                assert!(proj.exists(), "project should exist: {}", proj.display());
            }
        } else {
            panic!("expected Solution variant");
        }
    }
}
