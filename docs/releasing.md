# How to make a release

1. Raise `version` in `Cargo.toml`, run `./test.sh` (it updates `Cargo.lock`), commit to `main`.
2. Wait until the workflows on `main` are green.
3. `git tag -a vX.Y.Z -m "What is new, in plain words"` (the message becomes the release notes).
4. `git push origin main vX.Y.Z`
5. The "Release" workflow builds, tests and publishes `VocalInk-macos-arm64.zip`,
   `VocalInk-linux-x86_64.tar.gz` and `SHA256SUMS`; the tag must equal the version.
6. Open the website and try both downloads.

If it fails before publishing, delete the tag (`git push origin :vX.Y.Z`), fix, tag again.

The website is published by itself when `site/` changes on `main` (once: repository
Settings → Pages → Source: GitHub Actions). After a change to the models, run
`python3 tests/site/models.py` and commit `site/models.json`.
