# Releasing

A release is a git tag. Everything else happens in
[`.github/workflows/release.yml`](../.github/workflows/release.yml).

```
git tag v0.9.0
git push origin v0.9.0
```

Nothing built locally is ever uploaded by hand, so what people download can always be traced to a
commit and a workflow run. The workflow runs the tests, builds `Nostos.exe` with
`scripts/publish.ps1`, writes and signs the checksums, attests the build and creates the release.

If a run fails before it has published anything, start it again from the Actions page with the
existing tag. The tag itself never moves.

## Before tagging

- [ ] `cargo test --workspace` passes. CI runs it again on the tag; running it here saves
      re-tagging.
- [ ] `CHANGELOG.md` has a section for the version. The release page carries no list of changes.
- [ ] If `SIGNING_PUBLIC_KEY_BASE64` changed, the changelog says so loudly: everyone on an older
      build has to download by hand once.

## What a release contains

| Asset | What it is |
| --- | --- |
| `Nostos.exe` | The whole application in one native file, carrying the background service and the watcher. No installer, no runtime. |
| `SHA256SUMS.txt` | Its hash, in `sha256sum` format. |
| `SHA256SUMS.txt.sig` | ECDSA P-256 signature over that file's exact bytes. |

The text of the release page is a short table saying which file is for what. GitHub's generated
release notes stay off: no "What's Changed", no contributors, no changelog link.

There is no MSI on purpose. The application installs its own service on first launch behind one
administrator prompt, so an installer would be a second thing managing the same state, and an MSI
can only be upgraded by another elevated MSI install.

## Version numbers

The tag is the version. `v0.9.0` produces programs stamped `0.9.0`, and the workflow refuses any
tag that is not `vMAJOR.MINOR.PATCH`: the updater understands nothing else, so `v0.9.0-beta` would
be invisible to every installed copy.

A build without a version is `0.0.0`. It counts every release as newer and never installs one on
its own.

## After it publishes

- [ ] Read the release page and remove anything somebody does not need to download the program.
- [ ] Download `Nostos.exe` from it and run
      `gh attestation verify Nostos.exe --repo rA9-001/Nostos`.
- [ ] On a machine running the previous version, check that it offers the update and that
      installing it works. **This is the step that matters**: a broken updater only shows in the
      field and cannot fix itself.
- [ ] Submit `Nostos.exe` to
      [Microsoft's false-positive form](https://www.microsoft.com/en-us/wdsi/filesubmission) and
      VirusTotal before announcing. The turnaround is usually a day or two.

## If a release is wrong

Do not move the tag. Whoever has already downloaded it would never see the replacement, because
the version number did not change. Tag the next patch version and publish that.

If the bad release is harmful, delete it from the releases page as well. The updater reads
`/releases/latest`, so nobody else is offered it.

## The signing key

The release workflow refuses to run without the secret `NOSTOS_SIGNING_KEY`, because every
installed copy refuses an unsigned release. The key is made once:

```powershell
cargo run -p release -- keygen --out key.pem
gh secret set NOSTOS_SIGNING_KEY --body (Get-Content key.pem -Raw)
```

**Back up `key.pem` before going any further**, for example in a password manager, then delete the
file. A GitHub secret can never be read back, so that is the only copy.

`keygen` prints the public half as a line of code. It goes into
[`release_integrity.rs`](../crates/core/src/updates/release_integrity.rs):

```rust
pub const SIGNING_PUBLIC_KEY_BASE64: &str = "MFkwEwYHKoZIzj0CAQ...";
```

Every build trusts that constant. **Changing it orphans everyone on an older copy**: their
application refuses releases signed with the new key, and they have to download once by hand.

### Signing offline, later

With the key in a repository secret, whoever controls the GitHub account can sign a release. The
same tool signs without CI:

```powershell
gh release download v0.9.0 --pattern SHA256SUMS.txt
cargo run -p release -- sign --checksums SHA256SUMS.txt --key-file key.pem
gh release upload v0.9.0 SHA256SUMS.txt.sig
```

Do that on a machine that is not the build machine and delete the secret, and taking over the
repository is no longer enough to ship signed code. The workflow would first have to stop signing
and stop insisting on the secret. `release -- verify --checksums … --signature … --public-key …`
checks a signature the way the updater does.
