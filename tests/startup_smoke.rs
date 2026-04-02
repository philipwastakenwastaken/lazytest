use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

#[test]
fn binary_emits_startup_progress_marker_within_watchdog_timeout() {
    let project_dir = TempDir::new().unwrap();
    let release_file = project_dir.path().join("release-startup.txt");
    let fake_bin_dir = project_dir.path().join("fake-bin");
    fs::create_dir_all(&fake_bin_dir).unwrap();
    write_fake_dotnet(&fake_bin_dir, &release_file).unwrap();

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

    let marker = "Starting up: discovering project...";
    let mut collected_stderr = Vec::new();
    let saw_marker = wait_for_stderr_line(
        &stderr_lines,
        marker,
        Duration::from_secs(2),
        &mut collected_stderr,
    );
    let still_running = child.try_wait().unwrap().is_none();

    cleanup_child(&mut child, &release_file);

    assert!(
        saw_marker,
        "did not observe the startup progress marker in time; stderr: {collected_stderr:?}"
    );
    assert!(
        still_running,
        "the binary exited before startup was still in flight; stderr: {collected_stderr:?}"
    );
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
fn write_fake_dotnet(bin_dir: &Path, release_file: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let script_path = bin_dir.join("dotnet");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "restore" ]; then
  while [ ! -f "{release_file}" ]; do
    sleep 0.05
  done
fi
exit 0
"#,
        release_file = release_file.display()
    );
    fs::write(&script_path, script)?;

    let mut permissions = fs::metadata(&script_path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&script_path, permissions)?;
    Ok(())
}

#[cfg(windows)]
fn write_fake_dotnet(bin_dir: &Path, release_file: &Path) -> std::io::Result<()> {
    let script_path = bin_dir.join("dotnet.cmd");
    let script = format!(
        r#"@echo off
if "%1"=="restore" (
:wait
if exist "{release_file}" goto done
powershell -NoProfile -Command "Start-Sleep -Milliseconds 50" >NUL 2>NUL
goto wait
)
:done
exit /b 0
"#,
        release_file = release_file.display()
    );
    fs::write(script_path, script)
}
