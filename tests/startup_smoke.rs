use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

struct SmokeProcess {
    _project_dir: TempDir,
    child: Child,
    stderr_lines: mpsc::Receiver<String>,
    release_file: PathBuf,
    args_log: PathBuf,
}

#[test]
fn startup_smoke_reports_restore_as_last_phase_when_restore_blocks() {
    assert_last_startup_phase_when_step_blocks("restore", "Starting up: restoring test project...");
}

#[test]
fn startup_smoke_reports_build_as_last_phase_when_build_blocks() {
    assert_last_startup_phase_when_step_blocks("build", "Starting up: building test project...");
}

#[test]
fn startup_smoke_reports_vstest_target_when_listing_blocks() {
    assert_last_startup_phase_when_step_blocks("vstest", "Starting up: listing tests from");
}

#[cfg(unix)]
#[test]
fn startup_smoke_reaches_listing_when_build_parent_exits_but_background_child_holds_stdout_open() {
    let mut smoke = start_with_fake_dotnet("vstest", None, true);

    let mut collected_stderr = Vec::new();
    let saw_listing = wait_for_stderr_line(
        &smoke.stderr_lines,
        "Starting up: listing tests from",
        Duration::from_secs(2),
        &mut collected_stderr,
    );

    cleanup_child(&mut smoke.child, &smoke.release_file);

    assert!(
        saw_listing,
        "did not observe the listing-tests marker after build parent exit; stderr: {collected_stderr:?}"
    );
}

#[test]
fn startup_smoke_surfaces_build_stdout_before_build_finishes() {
    let build_output = "BUILD OUTPUT MARKER";
    let mut smoke = start_with_fake_dotnet("build", Some(build_output), false);

    let mut collected_stderr = Vec::new();
    let saw_output = wait_for_stderr_line(
        &smoke.stderr_lines,
        build_output,
        Duration::from_secs(2),
        &mut collected_stderr,
    );
    let still_running = smoke.child.try_wait().unwrap().is_none();

    cleanup_child(&mut smoke.child, &smoke.release_file);

    assert!(
        saw_output,
        "did not observe streamed build output in time; stderr: {collected_stderr:?}"
    );
    assert!(
        still_running,
        "the binary exited before build output could remain in flight; stderr: {collected_stderr:?}"
    );
}

#[test]
fn startup_smoke_build_command_includes_no_restore() {
    let mut smoke = start_with_fake_dotnet("build", None, false);

    let mut collected_stderr = Vec::new();
    let saw_marker = wait_for_stderr_line(
        &smoke.stderr_lines,
        "Starting up: building test project...",
        Duration::from_secs(2),
        &mut collected_stderr,
    );

    cleanup_child(&mut smoke.child, &smoke.release_file);

    assert!(
        saw_marker,
        "did not observe the build marker in time; stderr: {collected_stderr:?}"
    );
    let args_log = fs::read_to_string(smoke.args_log).unwrap();
    assert!(
        args_log
            .lines()
            .any(|line| line.contains("build -c Debug --no-restore")),
        "expected build args to include --no-restore; logged args: {args_log:?}"
    );
}

fn assert_last_startup_phase_when_step_blocks(block_step: &str, expected_marker: &str) {
    let mut smoke = start_with_fake_dotnet(block_step, None, false);

    let mut collected_stderr = Vec::new();
    let saw_marker = wait_for_stderr_line(
        &smoke.stderr_lines,
        expected_marker,
        Duration::from_secs(2),
        &mut collected_stderr,
    );
    let still_running = smoke.child.try_wait().unwrap().is_none();

    cleanup_child(&mut smoke.child, &smoke.release_file);

    assert!(
        saw_marker,
        "did not observe the startup progress marker in time; stderr: {collected_stderr:?}"
    );
    assert!(
        still_running,
        "the binary exited before startup was still in flight; stderr: {collected_stderr:?}"
    );
}

fn start_with_fake_dotnet(
    block_step: &str,
    build_output_line: Option<&str>,
    hold_build_pipe_open: bool,
) -> SmokeProcess {
    let project_dir = TempDir::new().unwrap();
    let release_file = project_dir.path().join("release-startup.txt");
    let args_log = project_dir.path().join("dotnet-args.log");
    let fake_bin_dir = project_dir.path().join("fake-bin");
    fs::create_dir_all(&fake_bin_dir).unwrap();
    write_fake_dotnet(
        &fake_bin_dir,
        &release_file,
        &args_log,
        block_step,
        build_output_line,
        hold_build_pipe_open,
    )
    .unwrap();

    fs::write(
        project_dir.path().join("App.Tests.csproj"),
        r#"<Project><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_lazytest"))
        .current_dir(project_dir.path())
        .env("PATH", prepend_path(&fake_bin_dir))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr_lines = spawn_stderr_reader(child.stderr.take().unwrap());
    SmokeProcess {
        _project_dir: project_dir,
        child,
        stderr_lines,
        release_file,
        args_log,
    }
}

fn prepend_path(bin_dir: &Path) -> OsString {
    let mut paths = vec![bin_dir.to_path_buf()];
    if let Some(existing_path) = env::var_os("PATH") {
        paths.extend(env::split_paths(&existing_path));
    }
    env::join_paths(paths).unwrap()
}

fn spawn_stderr_reader(stderr: ChildStderr) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            match line {
                Ok(line) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    rx
}

fn wait_for_stderr_line(
    stderr_lines: &mpsc::Receiver<String>,
    needle: &str,
    timeout: Duration,
    collected_stderr: &mut Vec<String>,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            return false;
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        match stderr_lines.recv_timeout(remaining) {
            Ok(line) => {
                let matched = line.contains(needle);
                collected_stderr.push(line);
                if matched {
                    return true;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => return false,
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

fn cleanup_child(child: &mut Child, release_file: &Path) {
    let _ = fs::write(release_file, "");

    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

#[cfg(unix)]
fn write_fake_dotnet(
    bin_dir: &Path,
    release_file: &Path,
    args_log: &Path,
    block_step: &str,
    build_output_line: Option<&str>,
    hold_build_pipe_open: bool,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let script_path = bin_dir.join("dotnet");
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> "{args_log}"
if [ "$1" = "build" ] && [ -n "{build_output_line}" ]; then
  printf '%s\n' "{build_output_line}"
fi
if [ "$1" = "build" ] && [ "{hold_build_pipe_open}" = "1" ]; then
  sh -c 'while [ ! -f "$1" ]; do sleep 0.05; done' sh "{release_file}" &
fi
if [ "$1" = "{block_step}" ]; then
  while [ ! -f "{release_file}" ]; do
    sleep 0.05
  done
fi
if [ "$1" = "vstest" ]; then
  for arg in "$@"; do
    case "$arg" in
      /ListTestsTargetPath:*)
        list_path="${{arg#/ListTestsTargetPath:}}"
        printf '%s\n' "A.Test1" > "$list_path"
        ;;
    esac
  done
fi
exit 0
"#,
        args_log = args_log.display(),
        build_output_line = build_output_line.unwrap_or(""),
        hold_build_pipe_open = if hold_build_pipe_open { "1" } else { "0" },
        block_step = block_step,
        release_file = release_file.display()
    );
    fs::write(&script_path, script)?;

    let mut permissions = fs::metadata(&script_path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script_path, permissions)?;
    Ok(())
}

#[cfg(windows)]
fn write_fake_dotnet(
    bin_dir: &Path,
    release_file: &Path,
    args_log: &Path,
    block_step: &str,
    build_output_line: Option<&str>,
    hold_build_pipe_open: bool,
) -> std::io::Result<()> {
    let script_path = bin_dir.join("dotnet.cmd");
    let script = format!(
        r#"@echo off
>> "{args_log}" echo %*
if "%1"=="build" if not "{build_output_line}"=="" echo {build_output_line}
if "%1"=="build" if "{hold_build_pipe_open}"=="1" start /b cmd /c "call :hold_open"
if "%1"=="{block_step}" (
:wait
if exist "{release_file}" goto done
powershell -NoProfile -Command "Start-Sleep -Milliseconds 50" >NUL 2>NUL
goto wait
)
if "%1"=="vstest" (
for %%a in (%*) do (
  set "arg=%%~a"
  call :maybe_write_list
)
)
:done
exit /b 0

:maybe_write_list
if not "%arg:~0,21%"=="/ListTestsTargetPath:" goto :eof
set "list_path=%arg:~21%"
> "%list_path%" echo A.Test1
goto :eof

:hold_open
:hold_wait
if exist "{release_file}" goto :eof
powershell -NoProfile -Command "Start-Sleep -Milliseconds 50" >NUL 2>NUL
goto hold_wait
"#,
        args_log = args_log.display(),
        build_output_line = build_output_line.unwrap_or(""),
        hold_build_pipe_open = if hold_build_pipe_open { "1" } else { "0" },
        block_step = block_step,
        release_file = release_file.display()
    );
    fs::write(script_path, script)
}
