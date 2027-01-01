#![forbid(unsafe_code)]
use regex::Regex;
use std::{fs, path::Path, process::Command, sync::LazyLock};

static EXEC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[^a-z0-9_.-])(?:pythonw?[0-9.]*|pypy[0-9.]*|pipx?[0-9.]*|uvx|virtualenv|pytest|yt-dlp|uv\s+(?:pip|tool|run|sync|venv)|actions/setup-python|[\w./-]+\.pyw?)\b"#).unwrap()
});
static SPAWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:Command\s*::\s*new|Process\s*\(|probe\s*\(\s*"|executableURL|\.arg(?:s)?\s*\(|spawn\s*\(|#!\s*\/|\.executable|\.launchPath|\.command\s*\(|exec\s*\()[^;]{0,300}\b(?:pypy|pythonw?|pipx?|virtualenv|yt-dlp|pytest|uvx?)[\d.]*\b"#).unwrap()
});

fn violation(path: &str, body: &str) -> bool {
    if path == "deploy/mlx/adapter.py" {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap();
    if [".py", ".pyw", ".pyc", ".pyz"]
        .iter()
        .any(|s| name.ends_with(s))
        || matches!(
            name,
            "pyproject.toml" | "pipfile" | "pipfile.lock" | "uv.lock" | "pyvenv.cfg"
        )
        || name.starts_with("requirements") && name.ends_with(".txt")
    {
        return true;
    }
    if name == ".gitignore"
        || path == "crates/penelope-evals/ab/tasks.json"
        || (path.starts_with("crates/penelope-evals/scenarios/")
            && matches!(
                name,
                "scenario.toml" | "expected.jsonl" | "model.jsonl" | "surface.jsonl"
            ))
    {
        return false;
    }
    if name.ends_with(".md") || name.ends_with(".rst") {
        return false;
    }
    if body.starts_with("#!") && EXEC.is_match(body.lines().next().unwrap_or("")) {
        return true;
    }
    if matches!(
        lower.rsplit('.').next(),
        Some("rs" | "swift" | "js" | "ts" | "mjs" | "c" | "cpp")
    ) {
        return SPAWN.is_match(body)
            || body.contains("import PythonKit")
            || body.contains("scripts/v2/") && body.contains(".py");
    }
    if name.ends_with(".lock") || name.ends_with(".svg") {
        return false;
    }
    if name == "cargo.toml" && body.lines().any(|l| l.trim_start().starts_with("pyo3")) {
        return true;
    }
    body.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .any(|l| EXEC.is_match(l))
}

#[test]
fn detects_interpreters_and_installers() {
    for (path, body) in [
        ("a.py", ""),
        ("a.pyw", ""),
        ("run", "#!/usr/bin/env python3"),
        ("task.sh", "/usr/bin/python3.14 <<'END'"),
        ("Makefile", "pip install something"),
        ("workflow.yml", "uses: actions/setup-python@v5"),
        ("run", "uv run tool"),
        ("foo.sh", "exec tools/rtc.py"),
        ("app.rs", "Command::new(\n \"/opt/bin/python3\")"),
        ("ci", "python -c 'print(1)'"),
    ] {
        assert!(violation(path, body), "{path}")
    }
    for (path, body) in [
        ("deploy/mlx/adapter.py", ""),
        ("README.md", "python3 foo.py"),
        ("input.rs", "assert!(reject(\"python3 -c test\"));"),
        ("x.sh", "#!/bin/sh\nexec cargo test"),
    ] {
        assert!(!violation(path, body), "{path}")
    }
}
#[test]
fn native_runtime() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(list.status.success() && !list.stdout.is_empty());
    let mut bad = vec![];
    for file in std::str::from_utf8(&list.stdout)
        .unwrap()
        .split_terminator('\0')
    {
        if file == "crates/penelope-archtest/tests/runtime.rs" {
            continue;
        }
        let p = root.join(file);
        if !p.is_file() {
            continue;
        }
        let bytes = fs::read(p).unwrap();
        if violation(file, std::str::from_utf8(&bytes).unwrap_or("")) {
            bad.push(file)
        }
    }
    assert!(bad.is_empty(), "Dépendances interdites {bad:?}");
}
