import { useCallback, useEffect, useMemo, useState } from "react";
import { loadEnv } from "./env";
import {
  type AssetPolicyView,
  type AssetSymbol,
  type GuardedQuoteView,
  type PriceDataView,
  USDC_SAC_TESTNET,
  XLM_SAC_TESTNET,
  type YieldBloxComparisonView,
  fetchAssetPolicy,
  fetchCrossRateBtcXlm,
  fetchGuardedQuote,
  fetchStellarSacLastPrice,
  fetchYieldBloxComparison,
  formatFixedNumber,
  formatFixedPrice,
  isTestnetEnv,
  simulateAttackOnChain,
  simulateMultiAttackOnChain,
  submitLiveRecordQuoteTestnet,
} from "./soroban";

const ASSETS: AssetSymbol[] = ["BTC", "ETH", "XLM", "USDC"];

const SOURCE_NAMES: Record<string, string> = {
  CLINK: "Chainlink Proxy (18-dec)",
  RSTONE: "RedStone Multi-Feed",
  REFL: "Reflector SEP-40",
};

const DEMO_COLLATERAL_1M_USDC = 10_000_000_000_000n; // 1,000,000 USDC at 7 decimals
const DEMO_SPOOFED_100_USD = 1_000_000_000_000_000_0n; // $100.00 at 14 decimals
const USDC_HALF_DOLLAR_14 = 50_000_000_000_000n; // $0.50 at 14 decimals

export function App() {
  const env = useMemo(() => loadEnv(), []);
  const testnet = useMemo(() => isTestnetEnv(env), [env]);

  const [selectedAsset, setSelectedAsset] = useState<AssetSymbol>("BTC");
  const [quotes, setQuotes] = useState<Partial<Record<AssetSymbol, GuardedQuoteView>>>({});
  const [policies, setPolicies] = useState<Partial<Record<AssetSymbol, AssetPolicyView>>>({});
  const [xRateBtcXlm, setXRateBtcXlm] = useState<PriceDataView | null>(null);
  const [sacUsdcPrice, setSacUsdcPrice] = useState<PriceDataView | null>(null);
  const [sacXlmPrice, setSacXlmPrice] = useState<PriceDataView | null>(null);
  const [yieldBloxDemo, setYieldBloxDemo] = useState<YieldBloxComparisonView | null>(null);

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [simResult, setSimResult] = useState<GuardedQuoteView | null>(null);
  const [simLabel, setSimLabel] = useState<string | null>(null);
  const [simLoading, setSimLoading] = useState(false);
  const [attackMultiplier, setAttackMultiplier] = useState("100");
  const [attackTargetIdx, setAttackTargetIdx] = useState(2);

  const [recordLoading, setRecordLoading] = useState(false);
  const [recordTxHash, setRecordTxHash] = useState<string | null>(null);

  const refreshAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [quoteRes, policyRes] = await Promise.all([
        Promise.all(ASSETS.map((a) => fetchGuardedQuote(env, a))),
        Promise.all(ASSETS.map((a) => fetchAssetPolicy(env, a).then((p) => [a, p] as const))),
      ]);
      const [xRateRes, sacUsdcRes, sacXlmRes, lendingRes] = await Promise.allSettled([
        fetchCrossRateBtcXlm(env),
        fetchStellarSacLastPrice(env, USDC_SAC_TESTNET),
        fetchStellarSacLastPrice(env, XLM_SAC_TESTNET),
        fetchYieldBloxComparison(env, DEMO_COLLATERAL_1M_USDC, DEMO_SPOOFED_100_USD),
      ]);

      const nextQuotes: Partial<Record<AssetSymbol, GuardedQuoteView>> = {};
      for (const q of quoteRes) {
        nextQuotes[q.asset] = q;
      }
      const nextPolicies: Partial<Record<AssetSymbol, AssetPolicyView>> = {};
      for (const [sym, p] of policyRes) {
        nextPolicies[sym] = p;
      }

      setQuotes(nextQuotes);
      setPolicies(nextPolicies);
      setXRateBtcXlm(xRateRes.status === "fulfilled" ? xRateRes.value : null);
      setSacUsdcPrice(sacUsdcRes.status === "fulfilled" ? sacUsdcRes.value : null);
      setSacXlmPrice(sacXlmRes.status === "fulfilled" ? sacXlmRes.value : null);
      setYieldBloxDemo(lendingRes.status === "fulfilled" ? lendingRes.value : null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to query Stellar Testnet RPC");
    } finally {
      setLoading(false);
    }
  }, [env]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  const activeQuote = quotes[selectedAsset];
  const activePolicy = policies[selectedAsset];

  async function runAttackSimulation(mode: "spike" | "stale" | "multi" | "depeg") {
    setSimLoading(true);
    setError(null);
    try {
      if (mode === "depeg") {
        setSelectedAsset("USDC");
        const usdcSources = quotes.USDC?.readings.length ?? 0;
        const clampedIdx = Math.min(attackTargetIdx, Math.max(0, usdcSources - 1));
        const res = await simulateAttackOnChain(env, "USDC", clampedIdx, USDC_HALF_DOLLAR_14, 5);
        setSimLabel(`USDC $0.50 Depeg Crash (Source ${clampedIdx} vs $0.90 hard floor)`);
        setSimResult(res);
        return;
      }

      const targetQuote = quotes[selectedAsset];
      if (!targetQuote) return;
      const base = targetQuote.price > 0n ? targetQuote.price : 100_000_000_000_000n;
      const clampedIdx = Math.min(attackTargetIdx, Math.max(0, targetQuote.readings.length - 1));

      if (mode === "multi") {
        const res = await simulateMultiAttackOnChain(env, selectedAsset, [
          { sourceIdx: 0, spoofedPrice14: base * 50n, spoofedAgeSecs: 5 },
          { sourceIdx: 2, spoofedPrice14: base / 100n > 0n ? base / 100n : 1n, spoofedAgeSecs: 5 },
        ]);
        setSimLabel("2-Oracle Quorum Loss (Chainlink 50× + Reflector 0.01×)");
        setSimResult(res);
        return;
      }

      const mult = Math.max(1, Number.parseInt(attackMultiplier, 10) || 100);
      const spoofedPrice = mode === "spike" ? base * BigInt(mult) : base;
      const spoofedAge = mode === "stale" ? 999_999 : 5;
      const res = await simulateAttackOnChain(
        env,
        selectedAsset,
        clampedIdx,
        spoofedPrice,
        spoofedAge,
      );
      setSimLabel(
        mode === "spike"
          ? `${mult}× Single-Oracle Spike (Source ${clampedIdx})`
          : `Stale Feed Freeze (Source ${clampedIdx}, age 999,999s)`,
      );
      setSimResult(res);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Attack simulation failed");
    } finally {
      setSimLoading(false);
    }
  }

  async function handleRecordLiveQuote() {
    setRecordLoading(true);
    setError(null);
    setRecordTxHash(null);
    try {
      const { hash } = await submitLiveRecordQuoteTestnet(env, selectedAsset);
      setRecordTxHash(hash);
      await refreshAll();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to submit live record_quote transaction");
    } finally {
      setRecordLoading(false);
    }
  }

  return (
    <div className="shell">
      <header className="hero">
        <div className="badge">STELLAR PROTOCOL 30 · v0.2.0 TESTNET LIVE · SEP-40 + BLEND v2 SAC</div>
        <h1>PulseGuard</h1>
        <p className="subtitle">
          Universal SEP-40 Multi-Oracle Aggregator &amp; Fail-Closed Circuit Breaker unifying{" "}
          <strong>Chainlink</strong>, <strong>RedStone</strong>, and <strong>Reflector</strong> on
          Soroban. Supports Blend v2 <code>Asset::Stellar(SAC)</code> lookups, <code>twap</code>,{" "}
          <code>x_last_price</code>, and upgradeable stable addresses — engineered to block
          single-oracle exploits like the Feb 2026 $10.8M YieldBlox incident.
        </p>
        <div className="meta-row">
          <a
            className="pill-link"
            href={`https://lab.stellar.org/r/testnet/contract/${env.VITE_CONTRACT_ID}`}
            target="_blank"
            rel="noreferrer"
          >
            Oracle: {env.VITE_CONTRACT_ID.slice(0, 10)}...{env.VITE_CONTRACT_ID.slice(-6)}
          </a>
          <a
            className="pill-link"
            href={`https://lab.stellar.org/r/testnet/contract/${env.VITE_LENDING_DEMO_CONTRACT_ID}`}
            target="_blank"
            rel="noreferrer"
          >
            Lending Demo: {env.VITE_LENDING_DEMO_CONTRACT_ID.slice(0, 8)}...{env.VITE_LENDING_DEMO_CONTRACT_ID.slice(-6)}
          </a>
          <button className="btn-secondary" onClick={() => void refreshAll()} disabled={loading}>
            {loading ? "Querying Testnet..." : "Refresh Live Feeds"}
          </button>
          {testnet && (
            <button
              className="btn-primary"
              onClick={() => void handleRecordLiveQuote()}
              disabled={recordLoading}
            >
              {recordLoading ? "Submitting Tx..." : `Record Live ${selectedAsset} Quote (Testnet)`}
            </button>
          )}
        </div>
        {recordTxHash && (
          <div className="alert-ok">
            Live <code>record_quote({selectedAsset})</code> confirmed on Stellar Testnet:{" "}
            <a
              className="inline-link"
              href={`https://lab.stellar.org/r/testnet/tx/${recordTxHash}`}
              target="_blank"
              rel="noreferrer"
            >
              {recordTxHash.slice(0, 16)}...{recordTxHash.slice(-10)}
            </a>
          </div>
        )}
      </header>

      {error && <div className="alert-error">{error}</div>}

      <section className="grid">
        {ASSETS.map((sym) => {
          const q = quotes[sym];
          const isSelected = sym === selectedAsset;
          return (
            <button
              key={sym}
              className={`card ${isSelected ? "card-active" : ""}`}
              onClick={() => {
                setSelectedAsset(sym);
                setSimResult(null);
                setSimLabel(null);
              }}
            >
              <div className="card-top">
                <span className="ticker">{sym}/USD</span>
                <span className={`status-pill ${q?.circuitOpen ? "pill-danger" : "pill-ok"}`}>
                  {q ? (q.circuitOpen ? `TRIPPED: ${q.tripReason}` : "HEALTHY") : "..."}
                </span>
              </div>
              <div className="price-main">
                {q ? formatFixedPrice(q.price, q.decimals) : "Loading..."}
              </div>
              <div className="card-foot">
                <span>
                  Quorum: <strong>{q ? `${q.healthyCount}/${q.configuredCount}` : "-"}</strong>
                </span>
                <span>
                  Spread: <strong>{q ? `${(q.spreadBps / 100).toFixed(2)}%` : "-"}</strong>
                </span>
              </div>
            </button>
          );
        })}
      </section>

      <section className="strip-grid">
        <div className="strip-card">
          <span className="muted">Blend v2 SAC · USDC</span>
          <strong className="num">
            {sacUsdcPrice ? formatFixedPrice(sacUsdcPrice.price, 14) : "..."}
          </strong>
          <span className="mono tiny">{USDC_SAC_TESTNET.slice(0, 10)}...{USDC_SAC_TESTNET.slice(-6)}</span>
        </div>
        <div className="strip-card">
          <span className="muted">Blend v2 SAC · XLM</span>
          <strong className="num">
            {sacXlmPrice ? formatFixedPrice(sacXlmPrice.price, 14) : "..."}
          </strong>
          <span className="mono tiny">{XLM_SAC_TESTNET.slice(0, 10)}...{XLM_SAC_TESTNET.slice(-6)}</span>
        </div>
        <div className="strip-card">
          <span className="muted">Cross-Rate · x_last_price(BTC, XLM)</span>
          <strong className="num">
            {xRateBtcXlm ? formatFixedNumber(xRateBtcXlm.price, 14, "XLM") : "..."}
          </strong>
          <span className="tiny muted">Derived on-chain via I256</span>
        </div>
      </section>

      {activeQuote && (
        <section className="panel">
          <div className="panel-head">
            <h2>Live Tri-Oracle Telemetry — {selectedAsset}/USD</h2>
            <span className="muted">Normalized to 14 decimals (Blend v2.1 / SEP-40 standard)</span>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Provider</th>
                  <th>Status</th>
                  <th>Normalized Price</th>
                  <th>Age</th>
                  <th>Contract</th>
                </tr>
              </thead>
              <tbody>
                {activeQuote.readings.map((r) => (
                  <tr key={r.label}>
                    <td>{SOURCE_NAMES[r.label] ?? r.label}</td>
                    <td>
                      <span
                        className={`status-pill ${r.status === "Healthy" ? "pill-ok" : "pill-danger"}`}
                      >
                        {r.status}
                      </span>
                    </td>
                    <td className="num">{formatFixedPrice(r.normalizedPrice, activeQuote.decimals)}</td>
                    <td className="num">{r.ageSecs}s</td>
                    <td className="mono">
                      {r.contract.slice(0, 8)}...{r.contract.slice(-6)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          {activePolicy && (
            <div className="policy-strip">
              <div className="policy-item">
                <span className="muted">Min Quorum</span>
                <strong className="num">{activePolicy.minQuorum} / {activeQuote.configuredCount}</strong>
              </div>
              <div className="policy-item">
                <span className="muted">Max Deviation / Spread</span>
                <strong className="num">{(activePolicy.maxDeviationBps / 100).toFixed(2)}% (±{(activePolicy.maxDeviationBps / 200).toFixed(2)}%)</strong>
              </div>
              <div className="policy-item">
                <span className="muted">Max Staleness</span>
                <strong className="num">{activePolicy.maxStalenessSecs}s</strong>
              </div>
              <div className="policy-item">
                <span className="muted">Hard Bounds</span>
                <strong className="num">
                  {activePolicy.minPrice > 0n ? formatFixedPrice(activePolicy.minPrice, 14) : "Unbounded"}
                  {" – "}
                  {activePolicy.maxPrice > 0n ? formatFixedPrice(activePolicy.maxPrice, 14) : "Unbounded"}
                </strong>
              </div>
            </div>
          )}
        </section>
      )}

      <section className="panel attack-panel">
        <div className="panel-head">
          <h2>On-Chain Attack Simulator (Read-Only)</h2>
          <span className="muted">
            Executes live <code>simulate_attack()</code> / <code>simulate_multi_attack()</code> on
            Stellar Testnet
          </span>
        </div>

        <div className="preset-row">
          <button
            className="btn-secondary"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("spike")}
          >
            1. 100× YieldBlox Spike (1 Oracle)
          </button>
          <button
            className="btn-danger"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("multi")}
          >
            2. 2-Oracle Quorum Loss (Trip Breaker)
          </button>
          <button
            className="btn-warning"
            disabled={simLoading || !quotes.USDC}
            onClick={() => void runAttackSimulation("depeg")}
          >
            3. USDC $0.50 Depeg Crash
          </button>
          <button
            className="btn-secondary"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("stale")}
          >
            4. Stale Feed Freeze
          </button>
        </div>

        <div className="controls">
          <label>
            Target Oracle (Single-Source Modes)
            <select
              value={attackTargetIdx}
              onChange={(e) => setAttackTargetIdx(Number(e.target.value))}
            >
              <option value={0}>0 · Chainlink Proxy</option>
              <option value={1}>1 · RedStone Multi-Feed</option>
              <option value={2}>2 · Reflector SEP-40</option>
            </select>
          </label>
          <label>
            Spike Multiplier (×)
            <input
              type="number"
              min="2"
              max="1000"
              value={attackMultiplier}
              onChange={(e) => setAttackMultiplier(e.target.value)}
            />
          </label>
          <button
            className="btn-secondary"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("spike")}
          >
            {simLoading ? "Simulating..." : `Run Custom ${attackMultiplier}× Spike`}
          </button>
        </div>

        {simResult && (
          <div className="sim-box">
            {simLabel && <div className="sim-label">{simLabel}</div>}
            <div className="sim-verdict">
              <span className={`status-pill ${simResult.circuitOpen ? "pill-danger" : "pill-ok"}`}>
                {simResult.circuitOpen
                  ? `CIRCUIT TRIPPED (${simResult.tripReason}) — SEP-40 RETURNS None`
                  : `ATTACK ISOLATED — MEDIAN SAFE (${simResult.healthyCount}/${simResult.configuredCount} QUORUM)`}
              </span>
              <strong className="num">
                Output Price: {simResult.circuitOpen ? "None (fail-closed)" : formatFixedPrice(simResult.price, simResult.decimals)}
              </strong>
            </div>
            <div className="sim-list">
              {simResult.readings.map((r) => (
                <div key={r.label} className="sim-item">
                  <span>{SOURCE_NAMES[r.label] ?? r.label}</span>
                  <span className="num">{formatFixedPrice(r.normalizedPrice, simResult.decimals)}</span>
                  <span className={`status-pill ${r.status === "Healthy" ? "pill-ok" : "pill-danger"}`}>
                    {r.status}
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}
      </section>

      {yieldBloxDemo && (
        <section className="panel">
          <div className="panel-head">
            <h2>Live Anti-YieldBlox Lending Consumer (Blend v2 SAC Demo)</h2>
            <span className="muted">
              1,000,000 USDC collateral (75% max LTV) vs $100 spoofed oracle spike on Testnet
            </span>
          </div>
          <div className="strip-grid">
            <div className="strip-card">
              <span className="muted">Unguarded Single-Oracle Max Borrow</span>
              <strong className="num danger-text">
                {formatFixedPrice(yieldBloxDemo.unguardedMaxBorrowUsd, yieldBloxDemo.priceDecimals)}
              </strong>
            </div>
            <div className="strip-card">
              <span className="muted">PulseGuard-Protected Max Borrow</span>
              <strong className="num ok-text">
                {formatFixedPrice(yieldBloxDemo.guardedMaxBorrowUsd, yieldBloxDemo.priceDecimals)}
              </strong>
            </div>
            <div className="strip-card">
              <span className="muted">Exploit Prevented On-Chain</span>
              <strong className="num gold-text">
                {formatFixedPrice(yieldBloxDemo.exploitPreventedUsd, yieldBloxDemo.priceDecimals)}
              </strong>
            </div>
          </div>
        </section>
      )}

      <section className="panel">
        <h2>Drop-In SEP-40 Integration (Blend v2.1 / Templar / DeFindex)</h2>
        <pre className="code-block">{`// Zero contract rewrites: point Blend v2 PoolOracle at PulseGuard (supports Asset::Stellar SAC!)
let sep40 = Sep40Client::new(&env, &pulseguard_contract_id);
let price_data = sep40
    .lastprice(&Asset::Stellar(usdc_sac_address))
    .expect("fail-closed: circuit breaker tripped");
let twap_5 = sep40.twap(&Asset::Stellar(usdc_sac_address), &5);`}</pre>
      </section>
    </div>
  );
}
