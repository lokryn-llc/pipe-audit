
# pipe-audit (pipa CLI)

**The `pipa` CLI: data contracts in TOML, routing to destination or quarantine, and a verifiable audit trail.**

The `pipe-audit` crate provides the `pipa` binary. It validates CSV and Parquet
files against TOML contracts, routes each file by the result, and records
every step in a sealed audit log. It is built on the `pipe-audit-core` engine.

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

### Recommended: Installers for Windows, macOS, and Linux

The easiest way to install the `pipa` CLI is to download a pre-compiled installer for your operating system from our latest GitHub Release.

**[➡️ Download the Latest Release from GitHub](https://github.com/lokryn-llc/pipe-audit/releases/latest)**

* **Windows:** Download the `.msi` file and run the graphical installer.
* **macOS:** Install via Homebrew (recommended) `brew install lokryn-suite/pipa/pipe-audit`
* **Linux:** Use the universal shell script.

---

### Alternate Method: Build from Source with `cargo`

This method is for advanced users who have a Rust development environment set up.

**1. Install the CLI:**
```bash
cargo install pipe-audit
```

**2. Windows Requirements:**
If you are on Windows, `cargo install` needs to compile the code from source, which requires the **Visual Studio C++ Build Tools**. You can download them directly from Microsoft.

  * **[Download Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)**

During the installation, make sure you select the "C++ build tools" workload.

-----


## 🛠️ Quick Start

First, initialize a new project structure with example contracts and configurations:

```bash
pipa init
```

Validate a specific contract:

```bash
pipa contract validate contracts/example.toml
```

Run all validation contracts defined in your project:

```bash
pipa run --all
```

Check system health and connectivity:

```bash
pipa health
```

List available validation profiles:

```bash
pipa profile list
```

Verify the integrity of an audit log:

```bash
pipa logs verify --all
```

👉 For full guides and examples, see the [📚 Documentation](https://docs.lokryn.com).

`pipa run` returns exit code `0` on successful validation and `1` for validation
failures, execution errors, missing contracts, or an empty `--all` run. Batch runs
continue through remaining contracts and fail if any contract fails.

-----

## 📄 License

This tool (`pipe-audit`, which installs as `pipa`) is licensed under the **MIT License**. See [LICENSE](LICENSE).

-----

## 📚 Documentation & Community

  - Full docs: [https://docs.lokryn.com](https://docs.lokryn.com)
  - Join the discussion on [Discord](https://discord.gg/4JJT9qEfCA)





