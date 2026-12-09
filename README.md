
# Pipe Audit

**Data contracts in TOML, checked as files enter your pipeline, with an audit trail you can verify.**

Pipe Audit validates CSV and Parquet files against contracts written in plain
TOML, routes each file to a destination or to quarantine based on the result,
and records every step in a sealed audit log. Use it as a **standalone CLI**
(`pipe-audit`, installs the `pipa` binary), as a **Rust library**
(`pipe-audit-core`), or both.

---

## ✨ Features
- **Contracts in a few lines of TOML.** File, column and multi-column rules
  (`not_null`, `unique`, `pattern`, `range`, `in_set`, `date_format`,
  `row_count`, `outlier_sigma` and more). No Python runtime, no scaffolding
  beyond `pipa init`.
- **Routing after the check.** A file that passes is written to
  `[destination]`, one that fails to `[quarantine]`: local disk, Amazon S3,
  Azure Blob or Google Cloud Storage, as CSV or Parquet. The whole file is
  routed (rows are not split) and the source is left in place.
- **An audit trail you can verify.** Every run, rule result and file write is
  logged as JSON with who ran it and where. Each routed file is recorded with
  its location, size and SHA-256. Daily logs are sealed into an encrypted hash
  ledger, and `pipa logs verify` reports any sealed log that was edited,
  deleted, renamed or injected.
- **One binary.** Installers for Windows, macOS and Linux, or embed the
  `pipe-audit-core` library in your own Rust code.

---

## 🚀 Installation

### CLI
Install the CLI globally (requires a recent Rust toolchain, edition 2024):

```bash
cargo install pipe-audit
```

This provides the `pipa` binary:

```bash
pipa init
pipa run --all
```

### Library
If you want to embed the engine in your own Rust project, add the core library:

```toml
[dependencies]
pipe-audit-core = "0.2"
```

---

## 🛠️ Quick Start (CLI)

Validate a contract:

```bash
pipa contract validate contracts/example.toml
```

Check system health:

```bash
pipa health
```

List available profiles:

```bash
pipa profile list
```

Verify logs:

```bash
pipa logs verify --all
```

👉 For full guides, examples, and contributor onboarding, see the [📚 Documentation](https://docs.lokryn.com).

`pipa run <contract>` and `pipa run --all` exit with code `0` when validation
succeeds and `1` when validation fails or cannot run. Running `--all` without
any contracts also exits with code `1`. Batch runs continue through the remaining
contracts after a failure and return a nonzero exit code if any contract failed.

---

### Route files after validation

Add sinks to a contract. Passing files go to `destination`, failing files to
`quarantine`; leave either out (or use `type = "not_moved"`) to skip it.

```toml
[source]
type = "local"
location = "data/orders.csv"

[destination]
type = "s3"
location = "s3://my-bucket/validated"
profile = "prod-s3"          # from profiles.toml
format = "parquet"           # optional; defaults to the source format

[quarantine]
type = "local"
location = "quarantine"
```

Output files are named `<stem>_<YYYYmmdd_HHMMSS>.<ext>` (with `_quarantine`
before the extension in quarantine).

### What the audit trail proves today

Sealing is tamper-evident on a single host: edits to a sealed log are
detected. It does not yet detect the ledger being rolled back to an older
copy, and the ledger key sits beside the logs, so someone with full write
access to the host can rewrite history. Hash-chained, signed checkpoints and
anchoring outside the host are on the roadmap.

---

## 📦 Library Usage

The crate is published as `pipe-audit-core` and imported as `pipa_core`.
Run it from a project created with `pipa init` (it reads `contracts/` and
`profiles.toml` from the working directory):

```rust
use pipa_core::audit_logging::JsonlLogger;
use pipa_core::contract::Executor;
use pipa_core::run::run_contract_validation;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let logger = JsonlLogger::default();
    let executor = Executor { user: "etl".into(), host: "worker-1".into() };
    // Validates contracts/example.toml against its configured source.
    let (outcome, _message) = run_contract_validation(&logger, "example", &executor, true).await?;
    println!("passed={} fail_count={}", outcome.passed, outcome.fail_count);
    Ok(())
}
```

`pipa logs verify --all` exits with code `1` if any sealed log was modified,
deleted, or never sealed, so it can run as a scheduled or CI integrity check.

---

## 📄 License

- **`pipe-audit-core`** (the library) is licensed under the **MIT License**.

- **`pipe-audit`** (the CLI, installs as `pipa`) is licensed under the **MIT License**.


See [LICENSE](LICENSE) for the full text. The Windows installer template retains its Apache-2.0 notice.

---

## 📚 Documentation & Community

- Full docs: [https://docs.lokryn.com](https://docs.lokryn.com)  
- Join the discussion on [Discord](https://discord.gg/4JJT9qEfCA)

---

## 🔮 Roadmap
- Hash-chained ledger with signed checkpoints, anchored outside the host
  (for example S3 Object Lock), and verification from that anchor
- Richer docs with end-to-end examples
- More connectors (databases, streaming sources)  

