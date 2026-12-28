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
published. Linux and Windows do not wait for the Mac, whose machines can take a
day to get: its file is added when its job has passed.

The website links to `releases/latest/download/NAME`. So that these links never
break, a release is marked "latest" only once it has files for every system the
latest one has. Until then it is on the releases page, and the website still
gives the one before (the notes say so). The first release has nothing before it:
it is latest even without the Mac file, and the website's Mac link leads nowhere
until that file is added.

## The first release

In this order:

1. Bring `main` up to what is to be released (merge `next` into it) and push it.
   `CHANGELOG.md` must have a section for the version in `Cargo.toml`.
2. GitHub → Settings → Pages → Source: GitHub Actions (for the website). The
   push of step 1 ran "Website" before this was set, and failed: Actions →
   Website → Run workflow, on `main`.
3. GitHub → Settings → Actions → General → Workflow permissions: tick "Allow
   GitHub Actions to create and approve pull requests" (for the monthly one).
4. Rehearse: Actions → Release → Run workflow, on `main`, with "dry run" ticked.
   It builds and tests every system and publishes nothing; the two "Publish"
   steps print what they would do. Go on when every job is green.
5. Create the branch: `git push origin main:release`. This releases at once.
6. When the run is done, try the downloads from the website, the Mac one too.

No secret or token of your own is needed.

## Each month

On the 1st, the workflow "Monthly release pull request" opens a pull request
from `monthly-release` (main plus a new version number) into `release`, when
main has something new and its tests are green.

1. In the pull request, open `CHANGELOG.md` and put the new section into plain
   words: it becomes the release notes. Commit on `monthly-release`.
2. Merge the pull request. Your merge starts the release (a pull request made
   by a workflow starts no checks of its own; that is why it looks at main's).
3. When the "Release" run is done, try the downloads from the website.

While that pull request is open, the workflow leaves it alone, so that your notes
stay; what came to main since is in the next release, or merge `main` into
`monthly-release` yourself.

The version number and the notes of earlier releases live on `release`; the
next month's pull request brings them along. A repair made directly on
`release` is kept; where main changed the same lines, main wins.

## At any other time

Write a section `## X.Y.Z` into `CHANGELOG.md`, raise `version` in `Cargo.toml`
(run `cargo build` so that `Cargo.lock` follows), commit to `main`, and merge
`main` into `release`. Or run the monthly workflow by hand (Actions → Run
workflow; "dry run" only shows what it would propose).

## When something fails

- A system's job failed: fix it on `release` (and on `main`), then push. What is
  already published stays; only missing files are added, and only as long as the
  version is the same. These are built from the commit of the release's tag, so a
  fix in the code needs a new version; a failure of GitHub's machines only needs
  "Re-run failed jobs".
- The Mac job never got a machine: Windows and Linux are published without it.
  In the first release the website's Mac link then leads nowhere; in a later one
  the website keeps giving the release before. GitHub gives up on a waiting job
  after a day, and until the run has ended a later one waits. Then "Re-run failed
  jobs", or "Run workflow" on `release` with "dry run" unticked: only the missing
  files are built and added.
- A "Publish" step failed and left a draft release: run it again. A draft of the
  same commit is completed, one of older code is replaced.
- A release is not "latest" because a system is missing for good: repair and
  release the next version, or on GitHub edit the release and tick "Set as the
  latest release" (then the website has no download for that system).
- To try the publishing script alone: `.github/release/test.sh` (part of
  `./test.sh`).
- To rehearse: "Run workflow" with "dry run" ticked builds and tests everything
  and prints what it would publish.

After a change to the models, run `python3 tests/site/models.py` and commit
`site/models.json`; the website is published by itself when `site/` changes on
`main`.
