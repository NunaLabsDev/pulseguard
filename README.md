# PulseGuard

**Universal SEP-40 Multi-Oracle Aggregator & Fail-Closed Circuit Breaker for Stellar Soroban (Protocol 30 "Bell").**

> Unifies **Chainlink Data Feeds Proxy (18-dec)**, **RedStone Multi-Feed**, and **Reflector SEP-40** behind a single upgradeable drop-in **SEP-40** contract — now with native **Blend v2 `Asset::Stellar(SAC)`** feeds, `twap`, `x_last_price`, multi-oracle attack simulation, and an on-chain **`GuardedLendingConsumer`** demo engineered to stop exploits like the **February 22, 2026 ~$10.8M YieldBlox incident**.

---

## Why PulseGuard Exists

1. **Real $10.8M Single-Oracle Failure on Stellar:** In February 2026, a thin-liquidity Stellar DEX oracle feed (`USTRY`) spiked ~100× (`$1.06 -> >$100`), draining ~$10.8M from a Blend v2 pool even though the lending contracts had zero bugs.
2. **ABI Fragmentation Across Stellar's 2026 Oracles:**
   - **Chainlink Data Feeds Proxy (`CBUF6IAD...`)**: custom `latest_round(data_id, 18)` returning `I256` + seconds (**not SEP-40**).
   - **RedStone Multi-Feed (`CBIHT4HV...`)**: custom `read_price_data_for_feed(feed_id)` returning `U256` + **milliseconds** (**not SEP-40**).
   - **Reflector External (`CCYOZJCO...`)**: native **SEP-40** `lastprice(Asset)` returning `i128` (14 decimals) + seconds.
3. **True Drop-In Protection for Blend v2.1, Templar, DeFindex & DEXs:** Any Soroban contract reading **SEP-40 (`lastprice`, `price`, `prices`, `twap`, `x_last_price`, `decimals`, `resolution`, `base`, `assets`)** can point to **PulseGuard** and immediately gain:
   - **Blend v2 `Asset::Stellar(SAC)` compatibility** (`XLM_SAC` and `USDC_SAC` registered on Testnet).
   - **Upgradeable stable contract address** (`upgrade(new_wasm_hash)` admin-gated, matching SEP-40 for immutable Blend pools).
   - **Fault-isolated tri-oracle aggregation** (`env.try_invoke_contract`).
   - **Canonical 14-decimal normalization + second/millisecond timestamp unification** (Protocol 30 / CAP-88 aware).
   - **Median calculation + automatic outlier isolation** (`max_deviation_bps`) + **hard bounds** (`min_price`/`max_price`).
   - **Fail-closed history & circuit breaker:** `lastprice()`, `price()`, `prices()`, and `twap()` all return `None` when quorum or spread bounds fail, when paused, or after `remove_asset`. `prices()` returns **newest-first**, and `record_quote` deduplicates per `resolution` bucket to prevent TWAP ring-buffer griefing.

---

## Live Stellar Testnet Deployment (v0.2.0 — Verified On-Chain)

| Artifact | Value |
| :--- | :--- |
| **Network** | Stellar Testnet (`Test SDF Network ; September 2015`, Protocol 30 "Bell") |
| **PulseGuard v0.2.0 Contract ID** | `CCBD6OXCNZ7UGRG2PA6UDTK2GXT64FUTGLBGPR3TIPE4KL3RVOOFLOX5` |
| **WASM SHA-256** | `e6af9138f00f3e5800d9b53c3593cfc3cbd2860f743b82e78f7cea3d39215f5e` (`33,989 B`, `soroban-sdk 30.0.0`, upgraded in-place [`d118cd28...4af1`](https://stellar.expert/explorer/testnet/tx/d118cd287e81bcfb1da093987ead39a2386326c50b4952921a1d652446ee4af1)) |
| **GuardedLendingConsumer Demo** | `CAKMRRH3KLGKG2BGRVJRO4YRG364ZAUJRPMVOW5PZ3CASIU47N4AYAJR` (WASM `4f8c859b...a5f3`, `7,301 B`) |
| **Upstream: Chainlink Proxy (18-dec)** | `CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4` |
| **Upstream: RedStone Multi-Feed** | `CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3` |
| **Upstream: Reflector External** | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` |
| **Upstream: Reflector FX** | `CCSSOHTBL3LEWUCBBEB5NJFC2OKFRC74OWEIJIZLRJBGAAU4VMU5NV4W` |
| **Registered Live Assets (7)** | `BTC/USD`, `ETH/USD`, `XLM/USD`, `USDC/USD` *(`[$0.90, $1.10]`)*, `EURC/USD` *(Crypto vs Live FX Peg, `[$0.85, $1.35]`)*, `Stellar(XLM_SAC)`, `Stellar(USDC_SAC)` |
| **Live Web Dashboard** | `https://pulseguard.pages.dev` *(strict CSP, zero `'unsafe-inline'`, 3-tab guided lab: Live Feeds, YieldBlox Replay & 5 Live VM Attacks)* |
| **Stellar Lab Explorer** | `https://lab.stellar.org/r/testnet/contract/CCBD6OXCNZ7UGRG2PA6UDTK2GXT64FUTGLBGPR3TIPE4KL3RVOOFLOX5` |

### Verified On-Chain `QuoteRecorded` Transaction Hashes (v0.2.0 Testnet)
- **BTC/USD:** `c92f2bc75e69efa282d99d239ae55eca123905bd518ac1f487661cbf744d3209`
- **ETH/USD:** `02630955d59b10f10f944d89137316e3d002b2208ada84d2ceebf0610e393a6c`
- **XLM/USD:** `971c3d634cb2a1392d0779a564cce87bdc1d1c6093732904d44d23de1047f426`
- **USDC/USD:** `99c561122909752ab87327098c2f75950157c86c901a3ce8cbefeaa7f57f3058`
- **EURC/USD (Crypto vs Live FX Peg):** `b14d4398296256030ae5d8b4287281460b903a035698b2c5356f9216e7c15d28` *(registered via `000696cf...f2f92`)*
- **Stellar(XLM_SAC):** `87e93cfa772ccd355249193462f2d6b7297d133b0f8d90baeaeb7e7dfa28e6fd`
- **Stellar(USDC_SAC):** `589bb5b5ce641d2aae2c9d2bc051c910231d15cc1db79ea736ae5103bcde2eb8`

*(Legacy v0.1.0 contract `CBLBJRJKVTLFE66HZUKJJTVES37SMKS3MG3JMWCVVKTQYVUHOKIYFL7K` remains live on Testnet; see [`deployments/testnet.json`](deployments/testnet.json) for current v0.2.0 metadata.)*

---

## Verification & Local Development

### 1. Run All Rust Tests + Property Fuzzing (512 randomized cases) & Build WASMs
```bash
git clone https://github.com/NunaLabsDev/pulseguard.git
cd pulseguard
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
stellar contract build --optimize
```

### 2. Run Machine-Checked Formal Verification (Kani + Z3 SMT)
```bash
./scripts/verify-formal.sh
```
Proves **7 bit-precise Kani harnesses** over `crates/pulseguard-math` (piecewise timestamp normalization over all `u64`, checked decimal scaling, `deviation_bps` identity/panic freedom, Knuth 0-1 sorting up to 4 sources, full-`i128` overflow-safe median bounds, `PriceHistory` timestamp monotonicity, and policy bounds) plus **4 unbounded Z3 SMT-LIB2 theorems** over $\mathbb{Z}$ (`formal/invariants.smt2`, also enforced in CI). *(Certora Sunbeam Soroban WASM verification is planned once a `CERTORAKEY` is provisioned for pre-Mainnet audit.)*

### 3. Verify Live Tri-Oracle Quotes, Blend SAC Feeds & YieldBlox Defense (Zero Keys Needed)
```bash
./scripts/verify-live.sh
```
Runs read-only Testnet simulations (`--send=no`) with Python assertions checking:
- `version == 2`, `decimals == 14`, `resolution == 300`, `base == {"Other":"USD"}`, `assets >= 7`.
- Live `guarded_quote` & `lastprice` for `BTC`, `ETH`, `XLM`, `USDC`, `EURC` (Crypto vs FX), `Stellar(XLM_SAC)`, `Stellar(USDC_SAC)`.
- Live `twap` and `x_last_price(BTC, XLM)`.
- 100× single-oracle spike isolated (`circuit_open == false`, `Outlier`), 2-oracle quorum loss trips breaker (`circuit_open == true`), USDC `$0.50` depeg hits `OutOfBounds`, EURC `$0.70` vs FX trips `circuit_open == true`.
- Live `GuardedLendingConsumer.check_borrow_power` + `simulate_yieldblox_comparison` exploit prevention.

### 4. Run the Web Dashboard Locally
```bash
cd web
cp .env.example .env
pnpm install
pnpm dev
```

---

## Drop-In SEP-40 Usage (Blend v2.1 / Templar / DeFindex)

```rust
// Zero contract rewrites: point Blend v2 PoolOracle at PulseGuard (supports Asset::Stellar SAC!)
let sep40 = Sep40Client::new(&env, &pulseguard_contract_id);
let price_data = sep40
    .lastprice(&Asset::Stellar(usdc_sac_address))
    .expect("fail-closed: circuit breaker tripped");
let twap_5 = sep40.twap(&Asset::Stellar(usdc_sac_address), &5);
```

---

## Honest Scope & Math Notes

- **Tolerance note:** `policy.max_deviation_bps` is enforced both per-feed against the initial median (Pass 3) and across total spread `(max - min) / final_median` (Pass 4), giving an effective symmetric spread tolerance of `±(max_deviation_bps / 2)`.
- **2-feed tie edge case:** When 1 of 3 feeds is unavailable and 1 of the remaining 2 spikes 100×, the median falls midway between them and both are marked `Outlier` (`healthy_count = 0 -> circuit_open = true`, fail-closed safe).
- **Testnet staleness:** Configured to `86400s` solely to accommodate Testnet oracle updater cadences; Mainnet should use `180s–600s`.
- **Not yet done:** Mainnet deployment, external security audit, 2-of-3 multisig admin rotation, and pull-based Pyth VAA verification.

## License

MIT — see [`LICENSE`](LICENSE).
