# PulseGuard

**Universal SEP-40 Multi-Oracle Aggregator & Fail-Closed Circuit Breaker for Stellar Soroban (Protocol 30 "Bell").**

> Unifies **Chainlink Data Feeds Proxy**, **RedStone Multi-Feed**, and **Reflector SEP-40** behind a single drop-in **SEP-40** contract — engineered to eliminate single-oracle exploits like the **February 22, 2026 ~$10.8M YieldBlox Blend v2 incident** without changing a single line of consuming DeFi contracts.

---

## Why PulseGuard Exists

1. **Real $10.8M Single-Oracle Failure on Stellar:** In February 2026, a thin-liquidity Stellar DEX oracle feed (`USTRY`) spiked ~100× (`$1.06 -> >$100`), draining ~$10.8M from a Blend v2 pool even though the lending contracts had zero bugs.
2. **ABI Fragmentation Across Stellar's 2026 Oracles:** Stellar now has institutional-grade oracle diversity, yet every provider speaks a different interface, decimal precision, and timestamp unit:
   - **Chainlink Data Feeds Proxy (`CBUF6IAD...`)**: custom `latest_round(data_id, decimals)` returning `I256` + seconds (**not SEP-40**).
   - **RedStone Multi-Feed (`CBIHT4HV...`)**: custom `read_price_data_for_feed(feed_id)` returning `U256` + **milliseconds** (**not SEP-40**).
   - **Reflector External (`CCYOZJCO...`)**: native **SEP-40** `lastprice(Asset)` returning `i128` (14 decimals) + seconds.
3. **Drop-In Protection for Blend v2.1, Templar, DeFindex, Curve & DEXs:** Any Soroban contract that already reads **SEP-40 (`lastprice`, `price`, `prices`, `decimals`, `resolution`, `base`, `assets`)** can point to **PulseGuard** and immediately gain:
   - **Fault-isolated tri-oracle aggregation** (`env.try_invoke_contract` — one reverting/paused upstream oracle never breaks the aggregator).
   - **Canonical 14-decimal normalization + second/millisecond timestamp unification** (Protocol 30 / CAP-88 aware).
   - **Median calculation + automatic outlier isolation** (`max_deviation_bps`).
   - **Hard RWA / stablecoin price bounds** (`min_price` / `max_price` — kills 100× spikes even if all feeds glitch).
   - **Fail-closed Circuit Breaker** (`lastprice()` returns `None` whenever quorum or spread bounds fail, or global kill-switch is paused).
   - **On-chain read-only Attack Simulator (`simulate_attack`)** to verify defenses live against real Testnet feeds.

---

## Live Stellar Testnet Deployment (Verified On-Chain)

| Artifact | Value |
| :--- | :--- |
| **Network** | Stellar Testnet (`Test SDF Network ; September 2015`, Protocol 30 "Bell") |
| **PulseGuard Contract ID** | `CBLBJRJKVTLFE66HZUKJJTVES37SMKS3MG3JMWCVVKTQYVUHOKIYFL7K` |
| **WASM SHA-256** | `dfa3651a1927800c2cc1ca0565b3572ae77d61c59e4ec066047e3d9a1af5c9bd` (`29,258 B`, `soroban-sdk 30.0.0`) |
| **Upstream: Chainlink Proxy** | `CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4` |
| **Upstream: RedStone Multi-Feed** | `CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3` |
| **Upstream: Reflector External** | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` |
| **Registered Live Tri-Oracle Assets** | `BTC/USD`, `ETH/USD`, `XLM/USD`, `USDC/USD` *(hard-bounded `[$0.90, $1.10]`)* |
| **Live Web Dashboard** | `https://pulseguard.pages.dev` *(zero-backend, live Stellar Testnet RPC + 1-click Attack Simulator)* |
| **Stellar Lab Explorer** | `https://lab.stellar.org/r/testnet/contract/CBLBJRJKVTLFE66HZUKJJTVES37SMKS3MG3JMWCVVKTQYVUHOKIYFL7K` |

### Verified On-Chain `QuoteRecorded` Transaction Hashes (Testnet)
- **BTC/USD (3/3 Healthy, 30 bps spread):** `bd779c4792be7002013929e40316f3990712440752c34062471f73f7647dc511`
- **ETH/USD (3/3 Healthy, 33 bps spread):** `78bced97a9e18424c50372bceda998fc1f95fecb1d731c9cba8ac5f1aa8e1882`
- **XLM/USD (3/3 Healthy, 65 bps spread):** `699d3ebde224f00192092996db48867fac53b7adfb23462cad18d363b37d44c0`
- **USDC/USD (3/3 Healthy, 0 bps spread):** `6eb64f47860cbb974e19a367c9951ba449d58c8890a04ab430a91a2815302343`

See [`deployments/testnet.json`](deployments/testnet.json) for full deployment metadata and registration transaction hashes.

---

## How to Run (1-Command Judge Verification)

### Prerequisites
- Rust stable with `wasm32v1-none` target (`rustup target add wasm32v1-none`)
- Stellar CLI `30.x` (`stellar --version`)
- Node.js `>=22` & `pnpm` (only for the optional web dashboard)

### 1. Run All Unit + Property/Fuzzing Tests (512 randomized attack cases) & Build WASM
```bash
git clone https://github.com/NunaLabsDev/pulseguard.git
cd pulseguard
cargo test
cargo clippy --all-targets -- -D warnings
stellar contract build --optimize
```

### 2. Verify Live Tri-Oracle Quotes & Replay the 100× YieldBlox Attack On-Chain (Zero Keys Needed)
```bash
./scripts/verify-live.sh
```
This runs read-only Testnet simulations (`--send=no`) against `CBLBJRJKVTLFE66HZUKJJTVES37SMKS3MG3JMWCVVKTQYVUHOKIYFL7K` querying live Chainlink + RedStone + Reflector prices for `BTC`, `ETH`, `XLM`, `USDC`, and executes two live on-chain attack simulations (`simulate_attack`):
1. Replaying a **100× spike** on Reflector for `BTC` → flagged `Outlier`, remaining `2/3` quorum keeps the median safe.
2. Replaying a **$100.00 spike** on `USDC` → blocked by hard price-band bounds (`OutOfBounds`).

### 3. Run the Live Zero-Backend Web Dashboard Locally
```bash
cd web
cp .env.example .env
# Set VITE_CONTRACT_ID=CBLBJRJKVTLFE66HZUKJJTVES37SMKS3MG3JMWCVVKTQYVUHOKIYFL7K in web/.env
pnpm install
pnpm dev
```

---

## Drop-In SEP-40 Usage (Blend v2.1 / Templar / DeFindex)

```rust
// Point any SEP-40 consumer at PulseGuard with zero contract changes:
let sep40 = Sep40Client::new(&env, &pulseguard_contract_id);
let price_data = sep40
    .lastprice(&Asset::Other(symbol_short!("BTC")))
    .expect("fail-closed: circuit breaker tripped");
```

---

## Honest Scope & Status

- **Working end-to-end on Stellar Testnet:**
  - `#![no_std]` Soroban Protocol 30 contract (`soroban-sdk = "=30.0.0"`, `overflow-checks = true`, `Persistent` storage TTL extensions, strict admin `require_auth`).
  - Live cross-contract reads against official Testnet **Chainlink Proxy**, **RedStone Multi-Feed**, and **Reflector External** contracts with fault-isolated `try_invoke_contract`.
  - Full **SEP-40** interface + forensic `guarded_quote`, keeper `record_quote` (with `QuoteRecorded` / `CircuitTripped` events), and read-only `simulate_attack`.
  - Unit tests + **512 `proptest` property/fuzzing cases** + zero-backend React/Vite live dashboard.
- **Not yet implemented / Post-Hackathon Roadmap:**
  - Mainnet deployment and external security audit (planned via SCF Audit Bank + 2-of-3 multisig admin transfer).
  - Pull-based Pyth Pro VAA verification adapter (current contract focuses on zero-gas-overhead push/state oracles: Chainlink, RedStone, Reflector).
  - Testnet staleness policy is set to `86400s` solely to accommodate slower Testnet oracle updater cadences; Mainnet defaults should use `180s–600s`.

---

## Code Originality

100% original code created from scratch on **December 18, 2026** for **Stellar Hacks: Full Orbit**.

## License

MIT — see [`LICENSE`](LICENSE).
