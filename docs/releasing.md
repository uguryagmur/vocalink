# Releases

A release is what is on the branch `release`. Every push to it (normally a merged
pull request) whose version in `Cargo.toml` has no release yet runs each system's
own tests (`mac.yml`, `windows.yml`, `linux.yml`, which runs `./test.sh`), builds
the files and publishes:

| File | For |
|---|---|
| `VocalInk-macos-arm64.zip` | Macs with Apple chips |
| `VocalInk-windows-x64-setup.exe`, `VocalInk-windows-x64.zip` | Windows 10 and 11 |
| `VocalInk-linux-x86_64.deb` | Ubuntu 22.04+, Debian 12+ |
| `VocalInk-linux-x86_64.rpm` | Fedora and other rpm systems |
| `VocalInk-linux-x86_64.tar.gz` | any Linux; installs for one user |
| `SHA256SUMS` | checksums of all of them |

The names carry no version, so `releases/latest/download/NAME` always works.

A system whose tests fail is left out and named in the notes; the others are
published. The tests of the page are in `linux.yml` and the page is the same
everywhere: when that fails, nothing is published, for any system. Linux and
Windows do not wait for the Mac, whose machines can take a day to get: its file
is added when its job has passed.

The publish jobs also attest the files (which run built them). That step may
fail without stopping a release; look at it once after the first one.

The website links to `releases/latest/download/NAME`. So that these links never
break, a release is marked "latest" only once it has files for every system the
latest one has. Until then it is on the releases page, and the website still
gives the one before (the notes say so).

## Settings of the repository

Once, by the owner. Each line: where to click, or the command (`R` stands for
`repos/uguryagmur/vocalink`).

1. **The monthly pull request** (needed before the 1st): Settings → Actions →
   General → Workflow permissions → "Allow GitHub Actions to create and approve
   pull requests".
   `gh api -X PUT R/actions/permissions/workflow -f default_workflow_permissions=read -F can_approve_pull_request_reviews=true`
2. **No force push or deletion of `main` and `release`:** Settings → Rules →
   Rulesets → New branch ruleset. Do not require status checks: the monthly
   pull request gets none and could never be merged.
   `echo '{"name":"branches","target":"branch","enforcement":"active","conditions":{"ref_name":{"include":["refs/heads/main","refs/heads/release"],"exclude":[]}},"rules":[{"type":"deletion"},{"type":"non_fast_forward"}]}' | gh api -X POST R/rulesets --input -`
3. **Release tags never move:** Rulesets → New tag ruleset, `v*`, restrict
   updates and deletions.
   `echo '{"name":"tags","target":"tag","enforcement":"active","conditions":{"ref_name":{"include":["refs/tags/v*"],"exclude":[]}},"rules":[{"type":"deletion"},{"type":"update"}]}' | gh api -X POST R/rulesets --input -`
4. **Alerts:** Settings → Advanced Security → Dependabot alerts.
   `gh api -X PUT R/vulnerability-alerts`
5. **Private reports of security problems** (`SECURITY.md` points there):
   Settings → Advanced Security → Private vulnerability reporting.
   `gh api -X PUT R/private-vulnerability-reporting`
6. **A stranger's pull request runs nothing unasked:** Settings → Actions →
   General → "Require approval for all external contributors".
   `gh api -X PUT R/actions/permissions/fork-pr-contributor-approval -f approval_policy=all_external_contributors`
7. **Website:** Settings → Pages → Source: GitHub Actions; Custom domain
   `vocalink.uguryagmur.com`, then "Enforce HTTPS" as soon as the certificate is there.
   The domain has a CNAME record to `uguryagmur.github.io`. A file `CNAME` in `site/`
   would do nothing. The old address, `uguryagmur.github.io/vocalink/`, leads there.
   `gh api -X PUT R/pages -f cname=vocalink.uguryagmur.com`, later with `-F https_enforced=true`

## Signing for Macs

Without these secrets the Mac app is signed ad hoc and a Mac warns when it is
first opened. With Apple's developer programme (paid, yearly) add under
Settings → Secrets and variables → Actions, all six:

| Secret | What |
|---|---|
| `MAC_CERT_P12` | the "Developer ID Application" certificate with its key, as base64 |
| `MAC_CERT_PASSWORD` | the password of that file |
| `MAC_SIGN_ID` | its name, "Developer ID Application: NAME (TEAM)" |
| `APPLE_API_KEY` | the text of an App Store Connect API key (`.p8`) |
| `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | the key's id and the issuer id |

`mac.yml` then signs, notarizes and staples, and fails rather than publish an
unsigned app. Then change what says "not signed": `.github/release/notes.sh`,
`site/index.html`, `README.md`.

## What is built in

Every Monday the workflow "Vulnerabilities" (`tools/audit.py`) asks RustSec and
OSV about the crates, the JavaScript in `ui/vendor` and llama.cpp. It fails on a
hit, and GitHub writes to you: update the part, or write it with the reason into
`tools/audit-accepted.txt`. Mermaid is updated by `tools/vendor-mermaid.sh
VERSION`, ProseMirror by `tools/vendor-prosemirror.sh`, Rust by the version in
`rust-toolchain.toml` (a commit of its own).

## Notes between releases

Write what users will notice under `## Next` in `CHANGELOG.md`, spelled exactly
so. The monthly workflow turns what is new there since the last release into
the section of the version, under the same headings (`**Fixed**` and such);
without anything new, it lists the commit messages. The `## Next`
heading stays on `main`; entries that are out may be deleted there at any time.

## Each month

On the 1st, the workflow "Monthly release pull request" opens a pull request
from `monthly-release` (main plus a new version number) into `release`, when
main has something new and its tests are green (a Mac that got no machine does not
count).

1. In the pull request, open `CHANGELOG.md` and put the new section into plain
   words: it becomes the release notes. Commit on `monthly-release`.
2. Merge the pull request with a merge commit, not squashed or rebased: the next
   month knows what is out by where `main` and `release` last met, which only a
   merge commit moves, so last month's notes would be told again. Your merge
   starts the release (a pull request made by a workflow starts no checks of its
   own; that is why it looks at main's).
3. When the "Release" run is done, try the downloads from the website.

While that pull request is open, the workflow leaves it alone, so that your notes
stay; what came to main since is in the next release, or merge `main` into
`monthly-release` yourself.

The version number and the notes of earlier releases live on `release`; the
next month's pull request brings them along. A repair made directly on
`release` is kept; where main changed the same lines, main wins.

## At any other time

Rename `## Next` in `CHANGELOG.md` to `## X.Y.Z` (or write that section), raise `version` in `Cargo.toml`
(run `cargo build` so that `Cargo.lock` follows), commit to `main`, and merge
`main` into `release`, in this order: GitHub may refuse a release whose workflows
`main` does not have. Or run the monthly workflow by hand (Actions → Run
workflow; "dry run" only shows what it would propose).

## When something fails

- A system's job failed: fix it on `release` (and on `main`), then push. What is
  already published stays; only missing files are added, and only as long as the
  version is the same. These are built from the commit of the release's tag, so a
  fix in the code, or in a workflow that needs a new file, needs a new version; a
  failure of GitHub's machines only needs "Re-run failed jobs".
- The Mac job never got a machine: Windows and Linux are published without it.
  The website keeps giving the release before. GitHub gives up on a waiting job
  after a day, and until the run has ended a later one waits. Then "Re-run failed
  jobs", or "Run workflow" on `release` with "dry run" unticked: only the missing
  files are built and added.
- A "Publish" step failed and left a draft release: run it again. A draft of the
  same commit is completed, one of older code is replaced.
- A "Publish" step failed after the release was public, and it is incomplete (a
  file, its line in `SHA256SUMS`, the notes or "latest" is missing): "Re-run
  failed jobs" of that run. "Run workflow" does not repair it, as it skips
  systems whose files are there.
- A release is not "latest" because a system is missing for good: repair and
  release the next version, or on GitHub edit the release and tick "Set as the
  latest release" (then the website has no download for that system).
- To try the publishing script alone: `.github/release/test.sh` (part of
  `./test.sh`).
- To rehearse: "Run workflow" with "dry run" ticked builds and tests everything
  and prints what it would publish.

After a change to the models, run `python3 tests/site/models.py` and commit
`site/models.json`; the website is published by itself when `site/` changes on
`main`. So what `site/` says about new functions goes to `main` only right before
the release that has them.
