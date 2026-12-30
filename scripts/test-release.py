"""Rejoue les étapes Git sans jeton, signature ni publication."""
import os
import re
from pathlib import Path
import subprocess
import tempfile
import textwrap

workflow = Path(".github/workflows/release.yml").read_text()
ci = Path(".github/workflows/ci.yml").read_text()
assert '--ref "$TAG"' in ci and 'expected="$GITHUB_SHA"' in ci
assert workflow.count("ref: " + "${{ needs.source.outputs.sha }}") == 4
assert workflow.count('test "$(git rev-parse HEAD)" = "$SOURCE_SHA"') == 4
# Les Mac ne servent qu'à livrer, et rien ne se livre sans eux.
jobs = {m[1]: m[2] for m in re.finditer(r"^  (\w+):\n((?:(?:    .*)?\n)+)", ci.split("\njobs:\n")[1], re.M)}
assert [n for n, j in jobs.items() if "runs-on: macos" in j] == ["verification"]
assert "    needs: version\n" in jobs["verification"]
assert "needs.version.outputs.nouvelle == 'true'" in jobs["verification"]
assert "    needs: [tests, lint, verification, dependances]\n" in jobs["livraison"]
assert "    if: github.ref == 'refs/heads/main' && github.event_name == 'push'\n" in jobs["livraison"]
resolve = textwrap.dedent(workflow.split("id: resolve", 1)[1].split("run: |\n", 1)[1].split("\n\n", 1)[0])

with tempfile.TemporaryDirectory() as tmp:
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=tmp, text=True).strip()

    git("init", "-q", "-b", "main")
    git("config", "user.email", "test@example.org")
    git("config", "user.name", "Test")
    git("commit", "-qm", "A", "--allow-empty")
    a = git("rev-parse", "HEAD")
    git("tag", "-a", "v1.0.158", "-m", "annotation")
    git("tag", "v0.17.50")
    git("commit", "-qm", "B", "--allow-empty")
    b = git("rev-parse", "HEAD")
    output = Path(tmp, "output")
    def check(tag, ref="refs/heads/main", expected="", success=True):
        output.write_text("")
        with tempfile.TemporaryDirectory() as run:
            env = dict(os.environ, TAG=tag, GITHUB_REF=ref, EXPECTED=expected,
                       GITHUB_SERVER_URL=tmp, GITHUB_REPOSITORY=".", GITHUB_OUTPUT=str(output),
                       GH_TOKEN="test", GITHUB_SHA=a if ref.startswith("refs/tags/") else b)
            result = subprocess.run(["bash", "-c", resolve], cwd=run, env=env, capture_output=True)
            assert (result.returncode == 0) == success
            if success:
                assert output.read_text().strip() == "sha=" + a
    check("v1.0.158")
    check("v1.0.158", "refs/tags/v1.0.158", a)
    check("v0.17.50", "refs/heads/0.17")
    check("v1.0.158", expected=b, success=False)
    check("v1.0.158", "refs/tags/v0.17.50", success=False)
    check("v1.0.159", success=False)

# Droits par défaut et immuabilité des actions, y compris les autres workflows.
for path in Path(".github/workflows").glob("*.yml"):
    body = path.read_text()
    assert "\npermissions:\n  contents: read\n" in body
    for action in re.findall(r"uses: (actions/\S+)", body):
        assert re.fullmatch(r"actions/[\w-]+@[\da-f]{40}", action), action
assert workflow.count("contents: write") == 1
assert "contents: write" in workflow.split("\n  publier:")[1]
assert ci.count("contents: write") == 1 and "actions: write" in ci.split("\n  livraison:")[1]
