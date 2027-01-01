#![forbid(unsafe_code)]
use penelope_archtest::workspace_root;
use regex::Regex;
use std::{fs, process::Command};

const CI: &str = include_str!("../../../.github/workflows/ci.yml");
const RELEASE: &str = include_str!("../../../.github/workflows/release.yml");

#[test]
fn v2_publishes_a_signed_archive_outside_the_v1_upgrade_path() {
    let name = "penelope-cli-${VERSION}-macos-universal.tar.gz";
    assert!(RELEASE.contains(&format!("tar -czf \"dist/{name}\"")));
    assert!(RELEASE.contains(&format!("tar -xzf {name} ")));
    assert!(!RELEASE.contains("dist/penelope-${VERSION}-macos-universal.tar.gz"));
    assert!(RELEASE.contains("minisign -V -P \"${MINISIGN_PUBLIC_KEY}\" -m dist/SHA256SUMS"));
}

#[test]
fn release_is_pinned_and_permissions_are_minimal() {
    assert!(CI.contains("--ref \"$TAG\"") && CI.contains("expected=\"$GITHUB_SHA\""));
    assert_eq!(
        RELEASE
            .matches("ref: ${{ needs.source.outputs.sha }}")
            .count(),
        4
    );
    assert_eq!(
        RELEASE
            .matches("test \"$(git rev-parse HEAD)\" = \"$SOURCE_SHA\"")
            .count(),
        4
    );
    let jobs = CI.split_once("\njobs:\n").unwrap().1;
    let headers = Regex::new(r"(?m)^  [\w-]+:\n").unwrap();
    let mut blocks = std::collections::BTreeMap::new();
    for m in headers.find_iter(jobs) {
        let body = &jobs[m.end()..];
        blocks.insert(
            m.as_str().trim().trim_end_matches(':'),
            headers.split(body).next().unwrap(),
        );
    }
    assert_eq!(
        blocks
            .iter()
            .filter(|(_, b)| b.contains("runs-on: macos"))
            .map(|(k, _)| *k)
            .collect::<Vec<_>>(),
        ["verification"]
    );
    assert!(blocks["verification"].contains("    needs: version\n"));
    assert!(blocks["verification"].contains("needs.version.outputs.nouvelle == 'true'"));
    assert!(blocks["livraison"].contains("    needs: [tests, lint, verification, dependances]\n"));
    assert!(
        blocks["livraison"]
            .contains("    if: github.ref == 'refs/heads/main' && github.event_name == 'push'\n")
    );
    let pinned = Regex::new(r"^actions/[\w-]+@[0-9a-f]{40}$").unwrap();
    let uses = Regex::new(r"uses:\s*(actions/\S+)").unwrap();
    for entry in fs::read_dir(workspace_root().join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        if !matches!(
            path.extension().and_then(|p| p.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let body = fs::read_to_string(path).unwrap();
        assert!(body.contains("\npermissions:\n  contents: read\n"));
        for action in uses.captures_iter(&body) {
            assert!(pinned.is_match(&action[1]), "{}", &action[1]);
        }
    }
    assert_eq!(RELEASE.matches("contents: write").count(), 1);
    assert!(
        RELEASE
            .split_once("\n  publier:")
            .unwrap()
            .1
            .contains("contents: write")
    );
    assert_eq!(CI.matches("contents: write").count(), 1);
    assert!(blocks["livraison"].contains("actions: write"));
}

#[test]
fn resolve_only_the_requested_commit() {
    let script = RELEASE
        .split_once("id: resolve")
        .unwrap()
        .1
        .split_once("run: |\n")
        .unwrap()
        .1
        .split_once("\n\n")
        .unwrap()
        .0;
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "test@example.org"]);
    git(&["config", "user.name", "Test"]);
    git(&["commit", "-qm", "A", "--allow-empty"]);
    let a = git(&["rev-parse", "HEAD"]);
    git(&["tag", "-a", "v1.0.158", "-m", "annotation"]);
    git(&["tag", "v0.17.50"]);
    git(&["commit", "-qm", "B", "--allow-empty"]);
    let b = git(&["rev-parse", "HEAD"]);
    for (tag, reference, expected, ok) in [
        ("v1.0.158", "refs/heads/main", "", true),
        ("v1.0.158", "refs/tags/v1.0.158", &a, true),
        ("v0.17.50", "refs/heads/0.17", "", true),
        ("v1.0.158", "refs/heads/main", &b, false),
        ("v1.0.158", "refs/tags/v0.17.50", "", false),
        ("v1.0.159", "refs/heads/main", "", false),
    ] {
        let run = tempfile::tempdir().unwrap();
        let output = run.path().join("output");
        let result = Command::new("bash")
            .args(["-c", script])
            .current_dir(run.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", run.path())
            .env("TAG", tag)
            .env("GITHUB_REF", reference)
            .env("EXPECTED", expected)
            .env("GITHUB_SERVER_URL", tmp.path())
            .env("GITHUB_REPOSITORY", ".")
            .env("GITHUB_OUTPUT", &output)
            .env("GH_TOKEN", "test")
            .env(
                "GITHUB_SHA",
                if reference.starts_with("refs/tags/") {
                    &a
                } else {
                    &b
                },
            )
            .output()
            .unwrap();
        assert_eq!(result.status.success(), ok);
        if ok {
            assert_eq!(
                fs::read_to_string(output).unwrap().trim(),
                format!("sha={a}")
            )
        }
    }
}
