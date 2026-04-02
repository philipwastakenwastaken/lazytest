//! Shared dotnet launcher resolution and runtime validation.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A required shared runtime for launching built test artifacts.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequiredRuntime {
    framework: &'static str,
    version_prefix: String,
}

impl RequiredRuntime {
    /// Build a runtime requirement from a target framework moniker such as
    /// `net8.0`, `net8.0-windows`, or `netcoreapp3.1`.
    pub fn from_target_framework(target_framework: &str) -> Option<Self> {
        let target_framework = target_framework.trim().to_ascii_lowercase();
        let version_prefix = if let Some(rest) = target_framework.strip_prefix("netcoreapp") {
            take_version_prefix(rest)?
        } else if let Some(rest) = target_framework.strip_prefix("net") {
            take_version_prefix(rest)?
        } else {
            return None;
        };

        Some(Self {
            framework: "Microsoft.NETCore.App",
            version_prefix,
        })
    }

    /// The shared framework name required by the target.
    pub fn framework(&self) -> &'static str {
        self.framework
    }

    /// The required version prefix, e.g. `8.0`.
    pub fn version_prefix(&self) -> &str {
        &self.version_prefix
    }

    /// Human-readable requirement text.
    pub fn display_name(&self) -> String {
        format!("{} {}", self.framework, self.version_prefix)
    }
}

fn take_version_prefix(input: &str) -> Option<String> {
    let version: String = input
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect();
    if version.contains('.') && version.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        Some(version)
    } else {
        None
    }
}

/// Where a launcher candidate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotnetLauncherSource {
    /// Resolved from the current process PATH.
    InheritedPath,
    /// Resolved by asking the user's shell for `dotnet`.
    ShellResolution,
    /// Resolved from a common install location.
    CommonLocation,
}

impl DotnetLauncherSource {
    fn label(self) -> &'static str {
        match self {
            Self::InheritedPath => "inherited PATH",
            Self::ShellResolution => "shell resolution",
            Self::CommonLocation => "common install location",
        }
    }
}

/// A selected dotnet launcher candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotnetLauncher {
    program: PathBuf,
    source: DotnetLauncherSource,
    /// The effective DOTNET_ROOT derived from the launcher binary's real location.
    /// When set, child processes inherit this so that testhost.dll (and similar
    /// framework-dependent executables) find the same runtimes that
    /// `dotnet --list-runtimes` reported during validation.
    effective_dotnet_root: Option<PathBuf>,
}

impl DotnetLauncher {
    /// Create a launcher that resolves `dotnet` from the current PATH at spawn time.
    /// Does not override DOTNET_ROOT — useful for tests with fake dotnet scripts.
    pub fn inherited_path() -> Self {
        Self {
            program: PathBuf::from("dotnet"),
            source: DotnetLauncherSource::InheritedPath,
            effective_dotnet_root: None,
        }
    }

    fn new(program: PathBuf, source: DotnetLauncherSource) -> Self {
        let effective_dotnet_root = detect_dotnet_root(&program);
        Self {
            program,
            source,
            effective_dotnet_root,
        }
    }

    /// Create a new process command for this launcher.
    ///
    /// If we resolved the launcher to a concrete path, we set `DOTNET_ROOT`
    /// on the child process to match the binary's real installation directory.
    /// This is critical on Nix (and similar setups) where the inherited
    /// `DOTNET_ROOT` can point to a different store path that lacks the
    /// required runtime, even though the binary itself has access to it.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        if let Some(root) = &self.effective_dotnet_root {
            cmd.env("DOTNET_ROOT", root);
        }
        cmd
    }

    /// The executable path or program name used to launch dotnet.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Where this launcher came from.
    pub fn source(&self) -> DotnetLauncherSource {
        self.source
    }

    /// Human-readable launcher description.
    pub fn display_name(&self) -> String {
        format!("{} ({})", self.program.display(), self.source.label())
    }
}

/// Result of selecting a dotnet launcher.
#[derive(Debug, Clone)]
pub(crate) struct DotnetLauncherResolution {
    pub launcher: Option<DotnetLauncher>,
    pub diagnostics: Vec<String>,
}

/// Resolve a dotnet launcher that can run all required runtimes.
pub(crate) fn resolve_dotnet_launcher(
    required_runtimes: &[RequiredRuntime],
) -> DotnetLauncherResolution {
    let mut diagnostics = Vec::new();
    let mut seen = HashSet::new();

    if let Some(path) = find_executable_on_path("dotnet") {
        if let Some(selection) = evaluate_candidate(
            DotnetLauncher::new(path, DotnetLauncherSource::InheritedPath),
            required_runtimes,
            &mut diagnostics,
            &mut seen,
        ) {
            return selection;
        }
    } else {
        diagnostics.push("No `dotnet` executable was found on the inherited PATH.".to_string());
    }

    if let Some(path) = resolve_dotnet_via_shell() {
        if let Some(selection) = evaluate_candidate(
            DotnetLauncher::new(path, DotnetLauncherSource::ShellResolution),
            required_runtimes,
            &mut diagnostics,
            &mut seen,
        ) {
            return selection;
        }
    } else {
        diagnostics.push("Shell resolution did not produce a usable `dotnet` path.".to_string());
    }

    for path in common_dotnet_locations() {
        if let Some(selection) = evaluate_candidate(
            DotnetLauncher::new(path, DotnetLauncherSource::CommonLocation),
            required_runtimes,
            &mut diagnostics,
            &mut seen,
        ) {
            return selection;
        }
    }

    if diagnostics.is_empty() {
        diagnostics.push("Unable to find any `dotnet` launcher candidates.".to_string());
    }

    DotnetLauncherResolution {
        launcher: None,
        diagnostics,
    }
}

fn evaluate_candidate(
    launcher: DotnetLauncher,
    required_runtimes: &[RequiredRuntime],
    diagnostics: &mut Vec<String>,
    seen: &mut HashSet<PathBuf>,
) -> Option<DotnetLauncherResolution> {
    let key = canonical_key(launcher.program());
    if !seen.insert(key) {
        return None;
    }

    if required_runtimes.is_empty() {
        diagnostics.push(format!(
            "Selected {} because no runtime requirement could be determined.",
            launcher.display_name()
        ));
        return Some(DotnetLauncherResolution {
            launcher: Some(launcher),
            diagnostics: diagnostics.clone(),
        });
    }

    match validate_launcher(&launcher, required_runtimes) {
        Ok(()) => {
            let root_info = match &launcher.effective_dotnet_root {
                Some(root) => format!(" DOTNET_ROOT overridden to {}.", root.display()),
                None => String::new(),
            };
            diagnostics.push(format!(
                "Selected {} because it provides {}.{root_info}",
                launcher.display_name(),
                display_required_runtimes(required_runtimes)
            ));
            Some(DotnetLauncherResolution {
                launcher: Some(launcher),
                diagnostics: diagnostics.clone(),
            })
        }
        Err(reason) => {
            diagnostics.push(format!("Rejected {}: {reason}", launcher.display_name()));
            None
        }
    }
}

fn validate_launcher(
    launcher: &DotnetLauncher,
    required_runtimes: &[RequiredRuntime],
) -> Result<(), String> {
    let mut cmd = launcher.command();
    let output = cmd
        .arg("--list-runtimes")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("failed to inspect runtimes via `--list-runtimes`: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            format!("`--list-runtimes` exited with {}", output.status)
        } else {
            format!("`--list-runtimes` exited with {}: {stderr}", output.status)
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let missing: Vec<String> = required_runtimes
        .iter()
        .filter(|runtime| !runtime_list_contains(&stdout, runtime))
        .map(RequiredRuntime::display_name)
        .collect();

    if missing.is_empty() {
        return Ok(());
    }

    let available_versions = available_versions_for_framework(&stdout, "Microsoft.NETCore.App");
    let available_versions = if available_versions.is_empty() {
        "none".to_string()
    } else {
        available_versions.join(", ")
    };

    Err(format!(
        "missing {} (available Microsoft.NETCore.App versions: {available_versions})",
        missing.join(", ")
    ))
}

fn runtime_list_contains(list_runtimes_output: &str, runtime: &RequiredRuntime) -> bool {
    list_runtimes_output.lines().any(|line| {
        let mut parts = line.split_whitespace();
        let framework = parts.next();
        let version = parts.next();
        framework == Some(runtime.framework())
            && version.is_some_and(|version| version.starts_with(runtime.version_prefix()))
    })
}

fn available_versions_for_framework(
    list_runtimes_output: &str,
    framework_name: &str,
) -> Vec<String> {
    list_runtimes_output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let framework = parts.next()?;
            let version = parts.next()?;
            (framework == framework_name).then(|| version.to_string())
        })
        .collect()
}

fn display_required_runtimes(required_runtimes: &[RequiredRuntime]) -> String {
    required_runtimes
        .iter()
        .map(RequiredRuntime::display_name)
        .collect::<Vec<_>>()
        .join(", ")
}

fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn find_executable_on_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        for candidate_name in executable_file_names(name) {
            let candidate = dir.join(&candidate_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(windows)]
fn executable_file_names(name: &str) -> Vec<String> {
    if Path::new(name).extension().is_some() {
        return vec![name.to_string()];
    }

    let path_ext = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    path_ext
        .split(';')
        .filter(|ext| !ext.is_empty())
        .map(|ext| format!("{name}{ext}"))
        .collect()
}

#[cfg(not(windows))]
fn executable_file_names(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

#[cfg(windows)]
fn resolve_dotnet_via_shell() -> Option<PathBuf> {
    let output = Command::new("cmd")
        .args(["/C", "where dotnet"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

#[cfg(not(windows))]
fn resolve_dotnet_via_shell() -> Option<PathBuf> {
    let shell = env::var_os("SHELL")?;
    let output = Command::new(shell)
        .args(["-lc", "command -v dotnet"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
}

fn common_dotnet_locations() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(dotnet_root) = env::var_os("DOTNET_ROOT") {
        candidates.push(PathBuf::from(dotnet_root).join(executable_file_name()));
    }

    #[cfg(windows)]
    {
        if let Some(dotnet_root_x86) = env::var_os("DOTNET_ROOT(x86)") {
            candidates.push(PathBuf::from(dotnet_root_x86).join(executable_file_name()));
        }
        if let Some(program_files) = env::var_os("ProgramFiles") {
            candidates.push(
                PathBuf::from(program_files)
                    .join("dotnet")
                    .join(executable_file_name()),
            );
        }
        if let Some(program_files_x86) = env::var_os("ProgramFiles(x86)") {
            candidates.push(
                PathBuf::from(program_files_x86)
                    .join("dotnet")
                    .join(executable_file_name()),
            );
        }
        if let Some(user_profile) = env::var_os("USERPROFILE") {
            candidates.push(
                PathBuf::from(user_profile)
                    .join(".dotnet")
                    .join(executable_file_name()),
            );
        }
    }

    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/usr/local/share/dotnet").join(executable_file_name()));
        candidates.push(PathBuf::from("/opt/homebrew/share/dotnet").join(executable_file_name()));
        candidates.push(PathBuf::from("/usr/share/dotnet").join(executable_file_name()));
        candidates.push(PathBuf::from("/usr/local/bin").join(executable_file_name()));
        candidates.push(PathBuf::from("/opt/homebrew/bin").join(executable_file_name()));

        if let Some(home) = env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join(".dotnet")
                    .join(executable_file_name()),
            );
        }
    }

    candidates
        .into_iter()
        .filter(|path| path.is_file())
        .collect()
}

#[cfg(windows)]
fn executable_file_name() -> &'static str {
    "dotnet.exe"
}

#[cfg(not(windows))]
fn executable_file_name() -> &'static str {
    "dotnet"
}

/// Detect the effective DOTNET_ROOT for a dotnet binary by following symlinks
/// to find the real installation directory.
///
/// The .NET runtime host locates shared frameworks via the directory tree rooted
/// at `DOTNET_ROOT`.  On Nix (and similar packaging systems), the PATH binary
/// can be a symlink chain that ultimately resolves to a "combined" store path
/// containing all required runtimes, while the *inherited* `DOTNET_ROOT`
/// environment variable may point to a different store path that only contains a
/// single SDK.  By resolving the real path we ensure child processes
/// (e.g. `testhost.dll`) look in the same place that `dotnet --list-runtimes`
/// reported during validation.
fn detect_dotnet_root(program: &Path) -> Option<PathBuf> {
    let canonical = fs::canonicalize(program).ok()?;
    let root = canonical.parent()?;

    // Sanity-check: the root should contain a `shared` subdirectory with
    // runtime frameworks.  If it doesn't, this isn't a standard dotnet layout
    // and we should not override the environment.
    if root.join("shared").is_dir() {
        Some(root.to_path_buf())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_requirement_parses_net8_target_framework() {
        let runtime = RequiredRuntime::from_target_framework("net8.0").unwrap();
        assert_eq!(runtime.framework(), "Microsoft.NETCore.App");
        assert_eq!(runtime.version_prefix(), "8.0");
    }

    #[test]
    fn runtime_requirement_parses_target_framework_with_platform_suffix() {
        let runtime = RequiredRuntime::from_target_framework("net8.0-windows").unwrap();
        assert_eq!(runtime.version_prefix(), "8.0");
    }

    #[test]
    fn runtime_requirement_parses_netcoreapp_target_framework() {
        let runtime = RequiredRuntime::from_target_framework("netcoreapp3.1").unwrap();
        assert_eq!(runtime.version_prefix(), "3.1");
    }

    #[test]
    fn runtime_requirement_ignores_dotnet_framework_targets() {
        assert_eq!(RequiredRuntime::from_target_framework("net48"), None);
    }

    #[test]
    fn runtime_listing_matches_required_runtime_prefix() {
        let runtime = RequiredRuntime::from_target_framework("net8.0").unwrap();
        let runtimes = "Microsoft.NETCore.App 8.0.12 [/tmp/dotnet/shared/Microsoft.NETCore.App]\n";
        assert!(runtime_list_contains(runtimes, &runtime));
    }

    #[test]
    fn detect_dotnet_root_returns_parent_when_shared_exists() {
        let tmp = std::env::temp_dir().join("lazytest_test_root");
        let shared = tmp.join("shared");
        let _ = fs::create_dir_all(&shared);
        let fake_bin = tmp.join("dotnet");
        let _ = fs::write(&fake_bin, "");

        let root = detect_dotnet_root(&fake_bin);
        let expected = fs::canonicalize(&tmp).unwrap();
        assert_eq!(root, Some(expected));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn detect_dotnet_root_returns_none_when_no_shared_dir() {
        let tmp = std::env::temp_dir().join("lazytest_test_root_no_shared");
        let _ = fs::create_dir_all(&tmp);
        let fake_bin = tmp.join("dotnet");
        let _ = fs::write(&fake_bin, "");

        let root = detect_dotnet_root(&fake_bin);
        assert_eq!(root, None);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn launcher_command_sets_dotnet_root_when_detected() {
        let tmp = std::env::temp_dir().join("lazytest_test_cmd_root");
        let shared = tmp.join("shared");
        let _ = fs::create_dir_all(&shared);
        let fake_bin = tmp.join("dotnet");
        let _ = fs::write(&fake_bin, "");

        let launcher = DotnetLauncher::new(fake_bin, DotnetLauncherSource::InheritedPath);
        let expected = fs::canonicalize(&tmp).unwrap();
        assert_eq!(launcher.effective_dotnet_root, Some(expected));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn inherited_path_launcher_does_not_set_dotnet_root() {
        let launcher = DotnetLauncher::inherited_path();
        assert_eq!(launcher.effective_dotnet_root, None);
    }
}
