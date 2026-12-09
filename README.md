
# Pipe Audit

**Universal data validation and compliance audit engine for structured data pipelines.**

`pipe audit` helps **data engineers, developers, and technical managers** enforce reproducible, compliance‑grade validation without heavy setup.  
Use it as a **Rust library** (`pipe-audit-core`), a **standalone CLI** (`pipe-audit` → installs the `pipa` binary), or both.

---

## ✨ Features
- **Cloud storage integration**: Azure Blob, Google Cloud Storage, Amazon S3  
- **Compliance‑grade audit logging**: tamper‑resistant, JSON‑structured logs for every action  
- **Simple TOML configuration**: define contracts, profiles, and validation rules in plain TOML  
- **Flexible usage**: embed as a Rust library or run as a CLI tool  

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
- Richer docs with end‑to‑end examples  
- Expanded connectors (databases, streaming sources)  
- Containerized API service built on `pipe-audit-core`  

