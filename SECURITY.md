# Security Policy & Responsible Disclosure

PulseGuard is a universal SEP-40 multi-oracle aggregator and fail-closed circuit breaker for Stellar Soroban (Protocol 30 "Bell").

## Scope & Network Status

- **Network:** **Stellar Testnet only** (`PulseGuard v0.2.0`: `CCBD6OXCNZ7UGRG2PA6UDTK2GXT64FUTGLBGPR3TIPE4KL3RVOOFLOX5`, `GuardedLendingConsumer`: `CAKMRRH3KLGKG2BGRVJRO4YRG364ZAUJRPMVOW5PZ3CASIU47N4AYAJR`).
- **Audit Status:** Unaudited hackathon/engineering build — **do not rely on this deployment for Mainnet collateral** until an external audit, Certora Sunbeam WASM proofs, Mainnet staleness parameters (`180s–600s`), and multisig admin rotation are completed.

## Verified Security Invariants

- **Fault-Isolated Tri-Oracle Aggregation:** Calls Chainlink Data Feeds Proxy (18-dec), RedStone Multi-Feed, and Reflector External via `env.try_invoke_contract`, normalizing prices to 14 decimals and timestamps to whole seconds.
- **Fail-Closed Circuit Breaker & Monotonicity:** `lastprice()`, `price()`, `prices()`, and `twap()` return `None` when quorum or spread bounds fail, when paused, or after `remove_asset`. `PriceHistory` rejects timestamp regressions, and `normalize_timestamp_secs` leaves malformed `>= 10^15` timestamps above `10^12` so they fail closed as `Stale`.
- **Automated & Formal Verification:** 14 Rust tests + 512 `proptest` fuzz cases, plus **7 Kani bit-precise harnesses** over `crates/pulseguard-math` and **4 unbounded Z3 SMT-LIB2 theorems** (`./scripts/verify-formal.sh`, Z3 enforced in CI).
- **Web Hardening:** Strict CSP on `https://pulseguard.pages.dev` (zero `'unsafe-inline'` scripts).

## Reporting a Vulnerability

Do **not** open a public GitHub issue for security vulnerabilities.

1. Email **`security@astronuna.com`** or use **GitHub Private Vulnerability Reporting** (*Security tab → Report a vulnerability*) on this repository.
2. Include reproduction steps, affected contract ID/function/URL, network (`testnet`), and impact assessment.
3. NunaLabs acknowledges valid security reports within 48 hours and coordinates responsible disclosure once patched.
