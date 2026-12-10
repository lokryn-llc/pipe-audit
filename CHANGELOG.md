# Changelog
All notable changes to this project will be documented in this file.

## [Unreleased]

## [0.3.1] - 2026-12-10
Release-pipeline fix; no library or CLI changes from 0.3.0.

### Fixed
- macOS release binaries build on `macos-15` (GitHub retired `macos-13`), so
  the GitHub Release and Homebrew formula publish again. 0.3.0 shipped to PyPI
  and crates.io only.
- Released-package smoke test: Windows temp-dir cleanup, and the merkle-tree
  e2e runs on Python 3.12+ (lokryn-merkle-tree's floor).

## [0.3.0] - 2026-12-09
One version for the CLI, the library crate and the Python package.

### Added
- Wheels for Linux (x86_64, aarch64), macOS (x86_64, arm64) and Windows
  (x64), published to PyPI as `pipe-audit` from version tags.
- Joint e2e test with merkle-tree (`e2e/merkle-tree/`), and a smoke test that
  installs the released packages from PyPI, crates.io and Homebrew and runs
  the bindings tests, conformance suite and e2e against them.
- `pipa --version` and `pipe_audit.__version__`.
- Python bindings in `python/` (PyPI `pipe-audit`, import `pipe_audit`),
  built with maturin over `pipe-audit-core`, and
  `pipa_core::validate::validate_bytes` for in-memory validation.
- Contract spec v1 (`pipa-core/spec/v1/`): one rule table (`rules.json`)
  shared with the Python package, a JSON Schema (`pipa contract schema`), and
  a shared conformance suite of 25 cases that both implementations run.
- `[contract] spec = 1` declares the spec version. Omitted means 1; any other
  value is rejected.
- `PIPA_LEDGER_ANCHOR` / `pipa logs verify --anchor`: checkpoints are copied
  to an anchor directory and verification checks the ledger still extends
  the newest one, closing the rollback gap.
- `pipa logs vkey` and `pipa logs migrate`.
- `pipa_core::ledger`: record hashes, Merkle tree, inclusion and consistency
  proofs, signed checkpoints. Reproduces merkle-tree's format 1 test vectors.

### Changed
- Homebrew tap moved to `lokryn-llc/pipa`: `brew install lokryn-llc/pipa/pipe-audit`.
- Contracts are checked strictly. Unknown sections, keys, rules and rule
  parameters, rules at the wrong level, wrong types and out-of-range values
  are all reported at once, with "did you mean" suggestions, instead of
  being silently ignored.
- Result `rule` names are the contract names (`not_null`, `row_count`,
  `compound_unique`) instead of `NotNull`, `RowCount`, `CompoundUnique`.
  File-level completeness reports as `completeness` on column `file`.
- A rule on a column that is not in the data now fails with
  ``column `x` not found`` instead of aborting the whole run.
- `exists` now reports `pass` instead of being dropped.
- The sealing ledger uses Lokryn ledger format 1, shared with merkle-tree:
  `logs/ledger.jsonl` (hash-chained records) and `logs/checkpoint`
  (Ed25519-signed C2SP checkpoint over the RFC 9162 Merkle root). It replaces
  the AES-GCM `hash_ledger.enc`; `pipa logs migrate` converts an old ledger.
- The signing key comes from `PIPA_LEDGER_KEY`, else `config/ledger.skey`.
  Verification needs only the public key (`PIPA_LEDGER_VKEY`,
  `config/ledger.vkey` or `--vkey`).

### Removed
- `min_between` and `max_between`, which parsed but never ran.


### Fixed
- A Parquet source routed to `[destination]` or `[quarantine]` without a
  `format` was written as CSV bytes into a `.parquet` file. Output now defaults
  to the source format (csv or parquet).
- A `[destination]` or `[quarantine]` without `location`, or a cloud sink
  without `profile`, panicked. It is now logged as `movement_error`.
- `movement_success` and `movement_quarantine` audit events now record
  `location=… bytes=… sha256=…` of the file written, so the sealed log proves
  where each file went and what was written.
- `pipa logs verify` no longer launders tampering. Sealing used to run after
  every logged event (verify included) and sealed whatever was on disk, so a
  backdated log, or a rewritten log after deleting the ledger, verified clean
  on the second run. Now a log dated on or before the newest sealed log is
  never sealed late, and a missing ledger is never silently restarted.
- A corrupted ledger, a wrong or missing key no longer panic (exit 101) on
  every command. Verify reports the problem and exits 1; other commands warn
  that sealing was skipped and keep working.
- Ledger writes are atomic (temp file + rename). Concurrent `pipa` runs used
  to crash reading a half-written ledger (15 of 16 parallel runs in testing).
- `pipa logs verify --date` with an invalid date, or with an empty ledger,
  passed. It now fails with a clear error or reports the log as unsealed.
- `pipa contract validate` always printed ✅ and exited 0, even for missing or
  unparsable contracts. It now accepts `name`, `name.toml` or a path, prints
  the parse error and exits 1.
- `date_format` failed every value for date-only formats like `%Y-%m-%d`.
- `type` compared dtype names case-sensitively against Polars' debug name, so
  `dtype = "int64"` failed on an Int64 column. Names are now case-insensitive
  and accept the Python package's aliases (`str`, `bool`).
- `pipa init` wrote an example contract that was invalid TOML and whose
  `row_count` limit was below the sample data's size, so the first `pipa run
  --all` failed.
- `pipa run` printed "Check logs for details" for configuration errors that
  were never logged; it now prints the reason. The completion message no
  longer says ✅ for a failed run and is printed once.

### Added
- `boolean` takes an optional `values` list that replaces the default tokens
  (true/false/1/0/t/f/yes/no/y/n, case-insensitive). Boolean-typed columns pass.
  The Python package now shares these semantics, and `pattern` matches anywhere
  in both engines (anchor with `^...$`).

### Changed
- `pipa init` starts an empty ledger. Projects created before this release
  whose ledger was never written should run `pipa init` once, which starts the
  ledger without touching existing files.
- The ledger lives in the logger's log directory (`<logs_dir>/hash_ledger.enc`)
  instead of always `logs/`.
- `VerificationSummary` and `LogVerification` gained an `error` field.
- `[contract] tags` and `[[columns]]` are optional, as they already were in the
  Python package (a contract can carry only file-level rules).

## [0.2.1] - 2025-11-10
### Changed
- Version bump for patch release
- Optimized release build for deployment

## [0.2.0] - 2025-11-10
### Added
- Pluggable logging infrastructure with `AuditLogger` trait
- `JsonlLogger` implementation for JSONL-based audit logging
- `NoOpLogger` implementation for testing and scenarios without logging
- New `audit_logging` public module exposing logging API
- Dependency injection pattern for logger implementations

### Changed
- Refactored logging system to use trait-based architecture
- Updated all engine functions to accept generic `AuditLogger` parameter
- Renamed public logging module from `logging` to `audit_logging` to avoid naming conflicts
- All CLI commands now accept and pass logger implementations to engine functions

### Internal
- Kept existing JSONL logging implementation as default
- Maintained backward compatibility with existing audit log schema
- Improved testability through dependency injection

## [0.1.3] - 2025-10-03
### Added
- Linked full documentation at https://docs.lokryn.com
- Added Discord community link
- Example contracts and profiles for contributors
- Initial integration test scaffold

## [0.1.2] - 2025-09-20
### Fixed
- Corrected validator edge cases for `not_null` and `range`
- Added Change log
