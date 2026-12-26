import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadEnv } from "./env";
import {
  type AssetPolicyView,
  type AssetSymbol,
  type BorrowPowerView,
  type GuardedQuoteView,
  PULSE_ATTACK_SPECS,
  type PriceDataView,
  type PulseAttackId,
  type PulseAttackResult,
  USDC_SAC_TESTNET,
  XLM_SAC_TESTNET,
  type YieldBloxComparisonView,
  fetchAssetPolicy,
  fetchAssetTwap,
  fetchBorrowPower,
  fetchCrossRateBtcXlm,
  fetchGuardedQuote,
  fetchStellarSacLastPrice,
  fetchYieldBloxComparison,
  formatAgeCompact,
  formatFixedNumber,
  formatFixedPrice,
  isTestnetEnv,
  runPulseGuardAttackSpec,
  simulateAttackOnChain,
  submitLiveRecordQuoteTestnet,
} from "./soroban";

type LabTab = "feeds" | "yieldblox" | "attacks";

const ASSETS: AssetSymbol[] = ["BTC", "ETH", "XLM", "USDC", "EURC"];

const SOURCE_NAMES: Record<string, string> = {
  CLINK: "Chainlink Proxy (18-dec)",
  RSTONE: "RedStone Multi-Feed (ms)",
  REFL: "Reflector SEP-40 (Crypto)",
  REFLFX: "Reflector SEP-40 (Live FX)",
};

const COLLATERAL_PRESETS = [
  { label: "$100K USDC", value: 1_000_000_000_000n },
  { label: "$1M USDC", value: 10_000_000_000_000n },
  { label: "$10M USDC", value: 100_000_000_000_000n },
];

const SPIKE_PRESETS = [
  { label: "10× Spike ($10)", value: 1_000_000_000_000_000n },
  { label: "100× Spike ($100)", value: 10_000_000_000_000_000n },
  { label: "500× Spike ($500)", value: 50_000_000_000_000_000n },
];

const VERIFIED_QUOTES: Array<{ label: string; tx: string }> = [
  { label: "BTC/USD", tx: "c92f2bc75e69efa282d99d239ae55eca123905bd518ac1f487661cbf744d3209" },
  { label: "ETH/USD", tx: "02630955d59b10f10f944d89137316e3d002b2208ada84d2ceebf0610e393a6c" },
  { label: "XLM/USD", tx: "971c3d634cb2a1392d0779a564cce87bdc1d1c6093732904d44d23de1047f426" },
  { label: "USDC/USD", tx: "99c561122909752ab87327098c2f75950157c86c901a3ce8cbefeaa7f57f3058" },
  { label: "EURC/USD (FX Peg)", tx: "b14d4398296256030ae5d8b4287281460b903a035698b2c5356f9216e7c15d28" },
  { label: "Stellar(XLM SAC)", tx: "87e93cfa772ccd355249193462f2d6b7297d133b0f8d90baeaeb7e7dfa28e6fd" },
  { label: "Stellar(USDC SAC)", tx: "589bb5b5ce641d2aae2c9d2bc051c910231d15cc1db79ea736ae5103bcde2eb8" },
];

function shortAddr(addr: string): string {
  if (addr.length <= 16) return addr;
  return `${addr.slice(0, 6)}...${addr.slice(-4)}`;
}

export function App() {
  const env = useMemo(() => loadEnv(), []);
  const testnet = useMemo(() => isTestnetEnv(env), [env]);

  const [activeTab, setActiveTab] = useState<LabTab>("feeds");
  const [selectedAsset, setSelectedAsset] = useState<AssetSymbol>("BTC");
  const [quotes, setQuotes] = useState<Partial<Record<AssetSymbol, GuardedQuoteView>>>({});
  const [policies, setPolicies] = useState<Partial<Record<AssetSymbol, AssetPolicyView>>>({});
  const [twaps, setTwaps] = useState<Partial<Record<AssetSymbol, bigint | null>>>({});
  const [xRateBtcXlm, setXRateBtcXlm] = useState<PriceDataView | null>(null);
  const [sacUsdcPrice, setSacUsdcPrice] = useState<PriceDataView | null>(null);
  const [sacXlmPrice, setSacXlmPrice] = useState<PriceDataView | null>(null);

  const [collateral7, setCollateral7] = useState<bigint>(COLLATERAL_PRESETS[1].value);
  const [spoofedPrice14, setSpoofedPrice14] = useState<bigint>(SPIKE_PRESETS[1].value);
  const [borrowPower, setBorrowPower] = useState<BorrowPowerView | null>(null);
  const [yieldBloxDemo, setYieldBloxDemo] = useState<YieldBloxComparisonView | null>(null);
  const [lendingLoading, setLendingLoading] = useState(false);

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [attackResults, setAttackResults] = useState<Partial<Record<PulseAttackId, PulseAttackResult>>>({});
  const [attackRunning, setAttackRunning] = useState<Partial<Record<PulseAttackId, boolean>>>({});
  const [runningAllAttacks, setRunningAllAttacks] = useState(false);

  const [recordLoading, setRecordLoading] = useState(false);
  const [recordTxHash, setRecordTxHash] = useState<string | null>(null);

  // Collapsible developer custom simulator state
  const [customTargetIdx, setCustomTargetIdx] = useState(0);
  const [customMultiplier, setCustomMultiplier] = useState("100");
  const [customSimLoading, setCustomSimLoading] = useState(false);
  const [customSimResult, setCustomSimResult] = useState<GuardedQuoteView | null>(null);

  const initialLoadDone = useRef(false);

  const refreshAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const [quoteRes, policyRes] = await Promise.all([
        Promise.all(ASSETS.map((a) => fetchGuardedQuote(env, a))),
        Promise.all(ASSETS.map((a) => fetchAssetPolicy(env, a).then((p) => [a, p] as const))),
      ]);
      const [twapSettled, xRateRes, sacUsdcRes, sacXlmRes, bpRes, cmpRes] =
        await Promise.allSettled([
          Promise.all(ASSETS.map((a) => fetchAssetTwap(env, a, 5).then((v) => [a, v] as const))),
          fetchCrossRateBtcXlm(env),
          fetchStellarSacLastPrice(env, USDC_SAC_TESTNET),
          fetchStellarSacLastPrice(env, XLM_SAC_TESTNET),
          fetchBorrowPower(env, collateral7),
          fetchYieldBloxComparison(env, collateral7, spoofedPrice14),
        ]);

      const nextQuotes: Partial<Record<AssetSymbol, GuardedQuoteView>> = {};
      for (const q of quoteRes) nextQuotes[q.asset] = q;
      const nextPolicies: Partial<Record<AssetSymbol, AssetPolicyView>> = {};
      for (const [sym, p] of policyRes) nextPolicies[sym] = p;
      const nextTwaps: Partial<Record<AssetSymbol, bigint | null>> = {};
      if (twapSettled.status === "fulfilled") {
        for (const [sym, v] of twapSettled.value) nextTwaps[sym] = v;
      }

      setQuotes(nextQuotes);
      setPolicies(nextPolicies);
      setTwaps(nextTwaps);
      setXRateBtcXlm(xRateRes.status === "fulfilled" ? xRateRes.value : null);
      setSacUsdcPrice(sacUsdcRes.status === "fulfilled" ? sacUsdcRes.value : null);
      setSacXlmPrice(sacXlmRes.status === "fulfilled" ? sacXlmRes.value : null);
      if (bpRes.status === "fulfilled") setBorrowPower(bpRes.value);
      if (cmpRes.status === "fulfilled") setYieldBloxDemo(cmpRes.value);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed to query Stellar Testnet RPC");
    } finally {
      setLoading(false);
    }
  }, [env, collateral7, spoofedPrice14]);

  useEffect(() => {
    if (!initialLoadDone.current) {
      initialLoadDone.current = true;
      void refreshAll();
    }
  }, [refreshAll]);

  const activeQuote = quotes[selectedAsset];
  const activePolicy = policies[selectedAsset];
  const activeTwap = twaps[selectedAsset];

  useEffect(() => {
    const maxIdx = Math.max(0, (activeQuote?.readings.length ?? 1) - 1);
    if (customTargetIdx > maxIdx) setCustomTargetIdx(0);
  }, [activeQuote, customTargetIdx]);

  async function refreshYieldBlox(nextCollateral: bigint, nextSpike: bigint) {
    setCollateral7(nextCollateral);
    setSpoofedPrice14(nextSpike);
    setLendingLoading(true);
    setError(null);
    try {
      const [bp, cmp] = await Promise.all([
        fetchBorrowPower(env, nextCollateral),
        fetchYieldBloxComparison(env, nextCollateral, nextSpike),
      ]);
      setBorrowPower(bp);
      setYieldBloxDemo(cmp);
    } catch (e) {
      setError(e instanceof Error ? e.message : "YieldBlox simulation failed");
    } finally {
      setLendingLoading(false);
    }
  }

  async function handleRunAttack(attackId: PulseAttackId) {
    setAttackRunning((prev) => ({ ...prev, [attackId]: true }));
    setError(null);
    try {
      const res = await runPulseGuardAttackSpec(env, attackId, quotes);
      setAttackResults((prev) => ({ ...prev, [attackId]: res }));
    } catch (e) {
      setError(e instanceof Error ? e.message : "Attack simulation failed");
    } finally {
      setAttackRunning((prev) => ({ ...prev, [attackId]: false }));
    }
  }

  async function handleRunAllAttacks() {
    setRunningAllAttacks(true);
    setError(null);
    try {
      for (const spec of PULSE_ATTACK_SPECS) {
        setAttackRunning((prev) => ({ ...prev, [spec.id]: true }));
        const res = await runPulseGuardAttackSpec(env, spec.id, quotes);
        setAttackResults((prev) => ({ ...prev, [spec.id]: res }));
        setAttackRunning((prev) => ({ ...prev, [spec.id]: false }));
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : "Attack suite failed");
    } finally {
      setRunningAllAttacks(false);
    }
  }

  async function handleCustomSpike() {
    if (!activeQuote) return;
    setCustomSimLoading(true);
    setError(null);
    try {
      const maxIdx = Math.max(0, activeQuote.readings.length - 1);
      const safeIdx = Math.min(customTargetIdx, maxIdx);
      const mult = Math.max(2, Number.parseInt(customMultiplier, 10) || 100);
      const base = activeQuote.price > 0n ? activeQuote.price : 100_000_000_000_000n;
      const res = await simulateAttackOnChain(env, selectedAsset, safeIdx, base * BigInt(mult), 5);
      setCustomSimResult(res);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Custom simulation failed");
    } finally {
      setCustomSimLoading(false);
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

  const passedAttacksCount = useMemo(
    () => PULSE_ATTACK_SPECS.filter((s) => attackResults[s.id]?.passed).length,
    [attackResults],
  );

  return (
    <div className="shell">
      <header className="hero">
        <div className="hero-top">
          <span className="status-pill">Live on Stellar Testnet · Protocol 30 · SEP-40</span>
        </div>
        <h1>PulseGuard</h1>
        <p className="hero-lead">
          One drop-in oracle firewall uniting <strong>Chainlink</strong>, <strong>RedStone</strong>,
          and <strong>Reflector</strong> on Soroban. If a single feed spikes 100× or goes stale,
          PulseGuard isolates it — or trips fail-closed to protect lending pools.
        </p>

        <div className="oracle-bar">
          <span>
            <strong>7 Live Feeds</strong> · Blend v2 SAC:{" "}
            <span className="num">USDC {sacUsdcPrice ? formatFixedPrice(sacUsdcPrice.price, 14) : "—"}</span>{" "}
            ·{" "}
            <span className="num">XLM {sacXlmPrice ? formatFixedPrice(sacXlmPrice.price, 14) : "—"}</span>{" "}
            ·{" "}
            <span className="num">
              1 BTC = {xRateBtcXlm ? formatFixedNumber(xRateBtcXlm.price, 14, "XLM") : "—"}
            </span>
          </span>
          <button
            type="button"
            className="refresh-btn"
            disabled={loading}
            onClick={() => void refreshAll()}
          >
            {loading ? "Refreshing..." : "Refresh Live"}
          </button>
        </div>
      </header>

      <main>
        {error && <div className="alert-error">{error}</div>}

        {/* Selectable Live Asset Strip */}
        <section className="asset-grid" aria-label="Live PulseGuard feeds">
          {ASSETS.map((sym) => {
            const q = quotes[sym];
            const isSelected = sym === selectedAsset;
            return (
              <button
                key={sym}
                type="button"
                className={isSelected ? "asset-card asset-card-active" : "asset-card"}
                onClick={() => {
                  setSelectedAsset(sym);
                  setCustomSimResult(null);
                }}
              >
                <div className="asset-top">
                  <span className="ticker">{sym}/USD</span>
                  <span className={q ? (q.circuitOpen ? "pill-danger-sm" : "pill-ok-sm") : "pill-idle"}>
                    {q ? (q.circuitOpen ? q.tripReason : "HEALTHY") : "..."}
                  </span>
                </div>
                <div className="price-main num">
                  {q ? formatFixedPrice(q.price, q.decimals) : "Loading..."}
                </div>
                <div className="asset-foot">
                  <span>
                    {sym === "EURC" ? "FX Peg" : "Quorum"}{" "}
                    <strong className="num">{q ? `${q.healthyCount}/${q.configuredCount}` : "—"}</strong>
                  </span>
                  <span>
                    Spread{" "}
                    <strong className="num">{q ? `${(q.spreadBps / 100).toFixed(2)}%` : "—"}</strong>
                  </span>
                </div>
              </button>
            );
          })}
        </section>

        {/* Single Core 3-Tab Guided Lab */}
        <section className="panel panel-highlight">
          <div className="tab-bar" role="tablist" aria-label="PulseGuard interactive lab">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "feeds"}
              className={activeTab === "feeds" ? "tab-btn tab-btn-active" : "tab-btn"}
              onClick={() => setActiveTab("feeds")}
            >
              1. Live Feeds &amp; Proof
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "yieldblox"}
              className={activeTab === "yieldblox" ? "tab-btn tab-btn-active" : "tab-btn"}
              onClick={() => setActiveTab("yieldblox")}
            >
              2. Replay $10.8M YieldBlox
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "attacks"}
              className={activeTab === "attacks" ? "tab-btn tab-btn-active" : "tab-btn"}
              onClick={() => setActiveTab("attacks")}
            >
              3. Try to Break It (5 Attacks)
            </button>
          </div>

          {activeTab === "feeds" && (
            <div className="tab-body">
              <div className="why-box">
                <strong>Why this matters:</strong> Chainlink returns 18-decimal <code>I256</code>{" "}
                in seconds, RedStone returns <code>U256</code> in milliseconds, and Reflector uses
                14-decimal SEP-40. PulseGuard normalizes them into one verified on-chain price with
                strict quorum and spread rules.
              </div>

              {activeQuote && (
                <>
                  <div className="table-wrap">
                    <table>
                      <thead>
                        <tr>
                          <th>Oracle Provider</th>
                          <th>Status</th>
                          <th>Price (14-dec)</th>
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
                                className={r.status === "Healthy" ? "pill-ok-sm" : "pill-danger-sm"}
                              >
                                {r.status}
                              </span>
                            </td>
                            <td className="num">
                              {formatFixedPrice(r.normalizedPrice, activeQuote.decimals)}
                            </td>
                            <td className="num">{formatAgeCompact(r.ageSecs)}</td>
                            <td className="mono">{shortAddr(r.contract)}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>

                  {activePolicy && (
                    <div className="diff-grid spaced-top">
                      <div className="diff-card">
                        <span className="muted">Min Quorum</span>
                        <strong className="num">
                          {activePolicy.minQuorum} / {activeQuote.configuredCount}
                        </strong>
                      </div>
                      <div className="diff-card">
                        <span className="muted">Max Spread</span>
                        <strong className="num">
                          {(activePolicy.maxDeviationBps / 100).toFixed(2)}% (±
                          {(activePolicy.maxDeviationBps / 200).toFixed(2)}%)
                        </strong>
                      </div>
                      <div className="diff-card">
                        <span className="muted">Live TWAP (5 snaps)</span>
                        <strong className="num">
                          {activeTwap ? formatFixedPrice(activeTwap, 14) : "—"}
                        </strong>
                      </div>
                      <div className="diff-card">
                        <span className="muted">Hard Price Bounds</span>
                        <strong className="num">
                          {activePolicy.minPrice > 0n
                            ? `${formatFixedPrice(activePolicy.minPrice, 14)} – ${formatFixedPrice(activePolicy.maxPrice, 14)}`
                            : "Median Guard"}
                        </strong>
                      </div>
                    </div>
                  )}

                  {testnet && (
                    <div className="cta-bar spaced-top">
                      <button
                        type="button"
                        className="btn btn-cta"
                        disabled={recordLoading}
                        onClick={() => void handleRecordLiveQuote()}
                      >
                        {recordLoading
                          ? "Submitting Testnet Proof..."
                          : `Record Live ${selectedAsset} Proof On-Chain (Testnet)`}
                      </button>
                      <span className="muted">
                        Uses a disposable Friendbot gas sponsor — emits a real{" "}
                        <code>QuoteRecorded</code> event.
                      </span>
                    </div>
                  )}

                  {recordTxHash && (
                    <div className="alert-ok">
                      Live <code>record_quote({selectedAsset})</code> confirmed on Stellar Testnet:{" "}
                      <a
                        className="inline-link"
                        href={`https://stellar.expert/explorer/testnet/tx/${recordTxHash}`}
                        target="_blank"
                        rel="noreferrer"
                      >
                        {shortAddr(recordTxHash)} ↗
                      </a>
                    </div>
                  )}
                </>
              )}
            </div>
          )}

          {activeTab === "yieldblox" && (
            <div className="tab-body">
              <div className="why-box">
                <strong>Why this matters:</strong> In Feb 2026, a single thin-liquidity oracle
                spiked ~100× and drained ~$10.8M from a Blend v2 pool. Adjust the collateral and
                spoofed price below to run the real <code>GuardedLendingConsumer</code> contract on
                Stellar Testnet.
              </div>

              <div className="control-groups">
                <div className="field">
                  <span>Collateral Deposited (USDC SAC)</span>
                  <div className="chip-row">
                    {COLLATERAL_PRESETS.map((p) => (
                      <button
                        key={p.label}
                        type="button"
                        disabled={lendingLoading}
                        className={collateral7 === p.value ? "amt-chip amt-chip-active" : "amt-chip"}
                        onClick={() => void refreshYieldBlox(p.value, spoofedPrice14)}
                      >
                        {p.label}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="field">
                  <span>Attack Spike on 1 Oracle Source</span>
                  <div className="chip-row">
                    {SPIKE_PRESETS.map((p) => (
                      <button
                        key={p.label}
                        type="button"
                        disabled={lendingLoading}
                        className={spoofedPrice14 === p.value ? "amt-chip amt-chip-active" : "amt-chip"}
                        onClick={() => void refreshYieldBlox(collateral7, p.value)}
                      >
                        {p.label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              {lendingLoading && <p className="muted spaced-top">Simulating live on Soroban VM...</p>}

              {yieldBloxDemo && (
                <div className="diff-grid spaced-top">
                  <div className="diff-card diff-card-danger">
                    <span className="muted">Unguarded Single-Oracle Max Borrow</span>
                    <strong className="num danger-text">
                      {formatFixedPrice(yieldBloxDemo.unguardedMaxBorrowUsd, yieldBloxDemo.priceDecimals)}
                    </strong>
                    <span className="tiny muted">Vulnerable to 1 spoofed feed</span>
                  </div>
                  <div className="diff-card diff-card-ok">
                    <span className="muted">PulseGuard-Protected Max Borrow</span>
                    <strong className="num ok-text">
                      {formatFixedPrice(yieldBloxDemo.guardedMaxBorrowUsd, yieldBloxDemo.priceDecimals)}
                    </strong>
                    <span className="tiny muted">
                      {borrowPower ? `${(borrowPower.maxLtvBps / 100).toFixed(0)}% LTV on live USDC` : "Fail-closed safe"}
                    </span>
                  </div>
                  <div className="diff-card diff-card-gold">
                    <span className="muted">Exploit Prevented On-Chain</span>
                    <strong className="num gold-text">
                      {formatFixedPrice(yieldBloxDemo.exploitPreventedUsd, yieldBloxDemo.priceDecimals)}
                    </strong>
                    <span className="tiny muted">
                      Reason: {yieldBloxDemo.circuitOpen ? yieldBloxDemo.tripReason : "Outlier isolated"}
                    </span>
                  </div>
                </div>
              )}
            </div>
          )}

          {activeTab === "attacks" && (
            <div className="tab-body">
              <div className="why-box">
                <strong>Why this matters:</strong> Don&apos;t trust slides — fire 5 real oracle
                attacks at our deployed Soroban contract right now. Every test simulates live
                against Testnet feeds and prints the exact VM verdict.
              </div>

              <div className="callout-row">
                <div className="attack-summary">
                  {passedAttacksCount > 0 && (
                    <span className="pill-gold num">
                      {passedAttacksCount}/{PULSE_ATTACK_SPECS.length} Defended
                    </span>
                  )}
                  <button
                    type="button"
                    className="btn btn-cta"
                    disabled={runningAllAttacks || !quotes.BTC}
                    onClick={() => void handleRunAllAttacks()}
                  >
                    {runningAllAttacks ? "Running 5 Live Attacks..." : "Run All 5 Live Attacks"}
                  </button>
                </div>
              </div>

              <div className="attack-list">
                {PULSE_ATTACK_SPECS.map((spec) => {
                  const res = attackResults[spec.id];
                  const isRunning = Boolean(attackRunning[spec.id]);
                  return (
                    <div key={spec.id} className="attack-row">
                      <div className="attack-copy">
                        <div className="attack-title">{spec.title}</div>
                        <p className="attack-desc">
                          <strong>Attack:</strong> {spec.attempt}
                        </p>
                        <p className="attack-desc">
                          <strong>Defense:</strong> {spec.defense}
                        </p>
                        {res && (
                          <div className={res.passed ? "attack-result ok-text" : "attack-result danger-text"}>
                            <strong>{res.headline}</strong> ·{" "}
                            <span className="num">{res.elapsedMs} ms</span>
                            <pre className="vm-trace">{`call:   ${res.rpcMethod}(${res.rpcInputSummary})
result: ${res.rawVmResponse}`}</pre>
                          </div>
                        )}
                      </div>
                      <div className="attack-action">
                        {res && (
                          <span className={res.passed ? "pill-ok-sm" : "pill-danger-sm"}>
                            {res.passed ? "Blocked" : "Check"}
                          </span>
                        )}
                        <button
                          type="button"
                          className="btn btn-glass btn-sm"
                          disabled={isRunning || runningAllAttacks || !quotes.BTC}
                          onClick={() => void handleRunAttack(spec.id)}
                        >
                          {isRunning ? "Testing..." : res ? "Re-run" : "Test"}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </section>

        {/* Single Collapsible Developer Drawer */}
        <details className="dev-drawer">
          <summary>
            For Developers: Custom Spike Simulator, Drop-In SEP-40 Code &amp; Verified On-Chain Proofs
          </summary>
          <div className="dev-body">
            <h3>Custom Single-Oracle Spike Simulator ({selectedAsset}/USD)</h3>
            <div className="controls">
              <label>
                Target Oracle Source
                <select
                  value={customTargetIdx}
                  onChange={(e) => setCustomTargetIdx(Number(e.target.value))}
                >
                  {(activeQuote?.readings ?? []).map((r, idx) => (
                    <option key={r.label} value={idx}>
                      {idx} · {SOURCE_NAMES[r.label] ?? r.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Spike Multiplier (×)
                <input
                  type="number"
                  min="2"
                  max="1000"
                  value={customMultiplier}
                  onChange={(e) => setCustomMultiplier(e.target.value)}
                />
              </label>
              <button
                type="button"
                className="btn btn-glass"
                disabled={customSimLoading || !activeQuote}
                onClick={() => void handleCustomSpike()}
              >
                {customSimLoading ? "Simulating..." : `Simulate ${customMultiplier}× Spike`}
              </button>
            </div>
            {customSimResult && (
              <pre className="code-block spaced-top">{`circuit_open: ${customSimResult.circuitOpen} (${customSimResult.tripReason})
healthy:      ${customSimResult.healthyCount}/${customSimResult.configuredCount}
output:       ${customSimResult.circuitOpen ? "None (fail-closed)" : formatFixedPrice(customSimResult.price, customSimResult.decimals)}
sources:      ${customSimResult.readings.map((r) => `${r.label}=${r.status}`).join(", ")}`}</pre>
            )}

            <div className="dev-section-divider">
              <h3>Drop-In SEP-40 Integration (Blend v2.1 / Templar / DeFindex)</h3>
              <pre className="code-block">{`let sep40 = Sep40Client::new(&env, &pulseguard_contract_id);
let price_data = sep40
    .lastprice(&Asset::Stellar(usdc_sac_address))
    .expect("fail-closed: circuit breaker tripped");
let twap_5 = sep40.twap(&Asset::Stellar(usdc_sac_address), &5);`}</pre>
            </div>

            <div className="dev-section-divider">
              <h3>Verified Live QuoteRecorded Transactions (Testnet)</h3>
              <div className="proof-pills">
                {VERIFIED_QUOTES.map((v) => (
                  <a
                    key={v.label}
                    className="pill-link"
                    href={`https://stellar.expert/explorer/testnet/tx/${v.tx}`}
                    target="_blank"
                    rel="noreferrer"
                  >
                    {v.label}: {shortAddr(v.tx)} ↗
                  </a>
                ))}
              </div>
            </div>
          </div>
        </details>
      </main>

      <footer className="trust-footer">
        <div className="formal-strip">
          14 Rust Tests · 512 Fuzz Cases · 7 Kani Formal Proofs · 4 Z3 SMT Theorems · MIT Open Source
        </div>
        <div className="footer-links">
          <a href="https://github.com/NunaLabsDev/pulseguard" target="_blank" rel="noreferrer">
            GitHub ↗
          </a>
          <a
            href={`https://lab.stellar.org/r/testnet/contract/${env.VITE_CONTRACT_ID}`}
            target="_blank"
            rel="noreferrer"
          >
            PulseGuard Contract ↗
          </a>
          <a
            href={`https://lab.stellar.org/r/testnet/contract/${env.VITE_LENDING_DEMO_CONTRACT_ID}`}
            target="_blank"
            rel="noreferrer"
          >
            Lending Demo ↗
          </a>
          <a href="https://dex.astronuna.com" target="_blank" rel="noreferrer">
            AstroDex (Live Consumer) ↗
          </a>
          <a href="https://clearrail.pages.dev" target="_blank" rel="noreferrer">
            ClearRail ↗
          </a>
        </div>
      </footer>
    </div>
  );
}
