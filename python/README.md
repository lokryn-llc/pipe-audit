# pipe-audit (Python)

Python bindings to the Pipe Audit Rust core, the same engine as the `pipa`
CLI. Contracts, rule results and the sealed audit log are identical across
both.

```python
import pipe_audit

contract = open("contracts/users.toml").read()

# Every problem at once, with "did you mean" suggestions.
for problem in pipe_audit.check_contract(contract):
    print(problem)

# Validate a Polars DataFrame (or CSV/Parquet bytes) in memory.
results = pipe_audit.validate(df, contract)

# Or run a contract end to end from a `pipa init` project:
# fetch, validate, route to destination or quarantine, write the audit log.
outcome = pipe_audit.run("users")

# Check the sealed audit log.
report = pipe_audit.verify_logs()
```

Install with `pip install pipe-audit` (`pipe-audit[polars]` for
`validate(df, ...)`). Build from source with `maturin develop` in this
directory.
