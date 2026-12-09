
# pipe-audit-core

**The engine behind Pipe Audit: TOML data contracts, routing to destination or quarantine, and a sealed audit log.**

`pipe-audit-core` provides the building blocks for defining and running validation contracts against structured data. Embed it to run the same contracts, routing and audit logging as the `pipa` CLI from your own Rust code. The crate is imported as `pipa_core`.

---

## ✨ Features
- **Cloud storage integration**: Built-in support for Azure Blob, Google Cloud Storage, and Amazon S3.
- **Routing**: Write passing files to a destination and failing files to quarantine (local, S3, Azure, GCS; CSV or Parquet).
- **Verifiable audit logging**: JSON logs for every action, sealed daily into an encrypted hash ledger; edits to sealed logs are detected.
- **Simple TOML configuration**: Define contracts, profiles, and validation rules programmatically or from TOML files.
- **A clean, modular API**: Interact with specific parts of the engine (contracts, profiles, health checks) through a clear and stable API.

---

## 🚀 Installation

Add `pipe-audit-core` as a dependency in your project's `Cargo.toml`:

```toml
[dependencies]
pipe-audit-core = "0.2"
```

-----

## 📦 API Overview

The library's functionality is exposed through several purpose-driven modules:

  * **`pipa_core::contract`**: Manage and execute validation contracts.
  * **`pipa_core::profile`**: List and test connection profiles.
  * **`pipa_core::health`**: Run system-level health and connectivity checks.
  * **`pipa_core::logs`**: Verify the integrity of audit logs.
  * **`pipa_core::init`**: Initialize a new project structure with example files.
  * **`pipa_core::run`**: A simple, top-level way to run a contract against a file. 
  * **`pipa_core::audit_logging`**: The JSONL audit logger and log entry types.

👉 For the full API reference, generate the documentation locally by running `cargo doc --open`.

-----

## 📄 License

This library (`pipe-audit-core`) is licensed under the **MIT License**. See [LICENSE](LICENSE).

-----

## 📚 Documentation & Community

  - Full docs: [https://docs.lokryn.com](https://docs.lokryn.com)
  - Join the discussion on [Discord](https://discord.gg/4JJT9qEfCA)
