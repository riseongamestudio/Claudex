# Isolated macOS candidate

Run from the repository root with Python 3.11 or later. Preparation is local and
captures exact working-tree bytes, including untracked source, all native UI
source trees, local Cargo path dependencies (including target-specific ones),
fixtures, shared assets and local Cargo `[patch]` trees. Build outputs and
`.git` directories are excluded; source file/directory symlinks fail closed.

```powershell
python rust-preview/native-ui/tools/mac_candidate.py rust-preview/native-ui/target/review338-next/mac --candidate 338-next
```

Inspect `source-manifest.json` and `preparation-receipt.json`. After the task
owner confirms the snapshot is ready, build that frozen snapshot:

```powershell
python -u rust-preview/native-ui/tools/mac_candidate.py rust-preview/native-ui/target/review338-next/mac --execute --snapshot-approved
```

The real SSH alias remains `riseon-mac`. Windows subprocesses are hidden. The
runner uses a unique `/tmp/claudex-native-*` stage. PeerLink supports two modes,
recorded explicitly in `peerlink_source` in both preparation receipts and the
source manifest:

- `vendored_patch`: Cargo retains the explicit base git revision
  `a34b63dc7b648e077661e8fe58cb21ff27ac2908`, with a `[patch]` for the exact same
  git URL pointing to `vendor/peerlink`. Its locked package must have no git or
  registry `source`. The complete SDK tree is snapshotted, including `LICENSE`,
  `Cargo.toml`, `src/stream.rs`, `src/lib.rs`, `src/bin/*` and any nested source
  directories. Every file has size/SHA256 plus a canonical SDK tree hash. The
  local preparer parses the TOML/lock and records its package version. The Mac
  system Python3.9 needs no extra parser: the runner verifies the hash-bound
  manifest and exact file set before compilation, preserves Cargo.toml
  and Cargo.lock byte-for-byte, and checks host-filtered offline Cargo metadata
  resolves to that staged SDK after compilation. It never falls back to the
  unpatched shared SDK cache.
- `pinned_git_cache`: without a local PeerLink patch, the lock must retain the
  base git revision. The existing `/tmp/claudex-peerlink-a34b63d` cache is checked
  against that revision; only Cargo's known `.cargo-ok` marker may be untracked.
  Manifest/lock substitutions to this local cache happen only in the stage.

Other PeerLink patch paths or a mismatched lock are rejected. No dependency,
app source, original manifest/lock or shared SDK cache is edited. The shared
compiler cache remains `/tmp/claudex-native-latest-312/native-ui/target`; an
exclusive directory lock prevents these runners from sharing it concurrently.

The runner checks fmt, tests, release packaging, strict ad-hoc codesigning,
linked libraries and two offscreen render fixtures. Successful results are
downloaded as `mac-result.tgz`, alongside stdout/stderr and a dispatch receipt.
The result includes `peerlink-resolution.json` and staging substitution details.
A dispatch journal prevents accidental re-execution of an uncertain operation.
Inspect that journal and the remote stage before retrying; use a fresh output
directory after diagnosing a terminal failure. Source archives are never
overwritten. No application is installed or launched, and no LaunchAgent,
installed application, device, account or running service is changed.

Offscreen success does not prove live compositor blur, input, IME,
accessibility, notification, tray or startup behavior. Packages are ad-hoc
signed and are not notarized.



After a successful result is downloaded, its SHA-256 is checked against the Mac.
The received remote stage, source archive and result archive are then removed.
A stage with an open file (including a running app's log) is retained. Use
`--retain-remote-stage` only for additional isolated diagnostics; the dispatch
receipt records whether cleanup completed or remains pending.

Install from the downloaded package rather than a build-stage path. Runtime
stdout/stderr belongs in a stable application log directory, never in the
temporary source/build stage.

The 4 GiB limit applies to the **entire** shared Cargo target, including
debug, release, Apple Silicon, Intel, examples and relay outputs. The runner
measures allocated disk space once per inode under its exclusive lock. It
checks before compilation, after packaging and on build failure. The target
may grow while Cargo is running. The build requires 20 GiB free after the
initial cleanup.

When over budget, the runner first removes unused older generations of the
Claudex package. It drops example builds and incremental data before
evicting other generated outputs from the oldest inactive Cargo profiles.
A later build may recompile dependencies. Open files, unknown top-level
content, symbolic links and the Cargo home are protected. If a Cargo lock is
in use, cleanup is deferred. A protected cache can stay over budget. The next
isolated build checks it again.

Inspect `compiler_cache.before` and `compiler_cache.final` in the dispatch
receipt for the measured bytes, number of removed entries and status.
`deferred` or `error` also emits a warning in the build log. An incomplete
cleanup does not cancel delivery of a verified application package.
