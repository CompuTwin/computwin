# Publishing the CompuTwin CLI

A push of a new version tag to `CompuTwin/computwin` starts
[Release CLI](https://github.com/CompuTwin/computwin/actions/workflows/release.yml).
The commit must be on the public repository's `main` history. A push to
`main` alone does not publish anything.

## Rehearse a release

In Actions, select **Release CLI → Run workflow → main**. The manual run
uses a test version and produces a short-lived artifact. It cannot publish
a GitHub release, create a tag or update Homebrew. The equivalent CLI command is

```sh
gh workflow run release.yml -R CompuTwin/computwin --ref main
```

On Apple silicon, the workflow builds with the pinned Rust toolchain and
locked dependencies. It embeds the tag version, packages the selected examples
and licenses, and ad hoc signs the arm64 executable. It checks the macOS 14
deployment target, linkage, build paths and a fresh extraction. The same Mac
installs the archive through Homebrew and runs the tap's formula tests. The
only temporary change to the candidate formula is a local download URL.
The executable is not notarized by Apple.

## Publish a reviewed revision

From the public checkout, sign in with `gh auth login` as a maintainer
with write access to both repositories. Set `TAG` to an unused
`vMAJOR.MINOR.PATCH-preview.N` or `vMAJOR.MINOR.PATCH` and `SHA` to the
full reviewed commit ID on public `main`. Check access and the revision
without creating a tag.

```sh
bash scripts/distribution/publish.sh --check "$TAG" "$SHA"
```

To publish the release and update Homebrew in one command, run

```sh
bash scripts/distribution/publish.sh --publish "$TAG" "$SHA"
```

Keep the terminal open. The command creates the tag, follows its release
run, verifies the published tag and starts the tap workflow immediately.
It waits for that run and checks the version in the public formula. Only
your local `gh` session coordinates the two workflows. No credential needs
to be copied between repositories.

A direct tag push also starts publication. If you push a tag directly or
close the terminal after tag creation, the scheduled tap check can still
pick up the published version. To avoid a scheduling delay, use the
manual tap command below once publication finishes. Never recreate a tag.

Only the publishing job has write access. It stages the tested CLI tarball,
examples ZIP and both SHA-256 files as a draft. It verifies the uploaded
digests and tag before making the draft public. A preview is marked as a
prerelease.

## Homebrew

The [tap workflow](https://github.com/CompuTwin/homebrew-tap/actions/workflows/update.yml)
is scheduled at minutes 17 and 47 each hour and checks previews too.
The release notes include the SHA-256 of the tested formula with its final
download URL in an HTML comment. The tap verifies the archive, its checksum
file and the complete proposed formula. It reuses the test result only when
the formula matches exactly and GitHub Actions published the release. For
other releases a separate Mac must install and test the new formula first.
The tap commits only the formula. Each repository uses its own job token.
No personal token or deploy key is stored.

To request an immediate check after publication, run

```sh
gh workflow run update.yml -R CompuTwin/homebrew-tap --ref main -f apply=true
```

Omit `-f apply=true` to check without writing. Add `-f install=true` to run
the installation again on another Mac. GitHub may delay scheduled jobs
or disable them [after 60 days without repository activity](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule).
Check that **Update CompuTwin** is active after a long pause.

## Recovery

- On a transient build failure, rerun the original tag run. A manual run is
  always a rehearsal. A source change needs a new tag.
- On an interrupted upload, inspect the unpublished draft and its assets.
  The publisher stops on an existing draft or release. Resolve a failed draft
  before rerunning. Never replace published files or move a published tag.
- If the tap fails, the previous formula remains available. Inspect the run,
  fix the problem and retry the tap workflow. A different binary needs a new
  version. Check installation with `brew update`, `brew upgrade computwin/tap/computwin`
  and `computwin --version`.

The package collects normal Rust dependencies from Cargo and native notices
from the verified Yosys and Tcl archives. Supplemental license texts in
`scripts/distribution/notices/` come from the corresponding upstream notices
shipped with [preview.4](https://github.com/CompuTwin/computwin/releases/tag/v0.2.0-preview.4).
Review new dependency versions that lack bundled notices before releasing.
