import { useCallback, useEffect, useMemo, useState } from "react";
import { loadEnv } from "./env";
import {
  type AssetSymbol,
  type GuardedQuoteView,
  fetchGuardedQuote,
  formatFixedPrice,
  simulateAttackOnChain,
} from "./soroban";

const ASSETS: AssetSymbol[] = ["BTC", "ETH", "XLM", "USDC"];

const SOURCE_NAMES: Record<string, string> = {
  CLINK: "Chainlink Proxy",
  RSTONE: "RedStone Multi-Feed",
  REFL: "Reflector SEP-40",
};

export function App() {
  const env = useMemo(() => loadEnv(), []);
  const [selectedAsset, setSelectedAsset] = useState<AssetSymbol>("BTC");
  const [quotes, setQuotes] = useState<Partial<Record<AssetSymbol, GuardedQuoteView>>>({});
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [simResult, setSimResult] = useState<GuardedQuoteView | null>(null);
  const [simLoading, setSimLoading] = useState(false);
  const [attackMultiplier, setAttackMultiplier] = useState("100");
  const [attackTargetIdx, setAttackTargetIdx] = useState(2);

  const refreshAll = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const results = await Promise.all(ASSETS.map((a) => fetchGuardedQuote(env, a)));
      const next: Partial<Record<AssetSymbol, GuardedQuoteView>> = {};
      for (const q of results) {
        next[q.asset] = q;
      }
      setQuotes(next);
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

  async function runAttackSimulation(mode: "spike" | "stale") {
    if (!activeQuote) return;
    setSimLoading(true);
    setError(null);
    try {
      const mult = Math.max(1, Number.parseInt(attackMultiplier, 10) || 100);
      const base = activeQuote.price > 0n ? activeQuote.price : 100_000_000_000_000n;
      const spoofedPrice = mode === "spike" ? base * BigInt(mult) : base;
      const spoofedAge = mode === "stale" ? 999_999 : 5;
      const res = await simulateAttackOnChain(
        env,
        selectedAsset,
        attackTargetIdx,
        spoofedPrice,
        spoofedAge,
      );
      setSimResult(res);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Attack simulation failed");
    } finally {
      setSimLoading(false);
    }
  }

  return (
    <div className="shell">
      <header className="hero">
        <div className="badge">STELLAR PROTOCOL 30 · TESTNET LIVE · SEP-40 DROP-IN</div>
        <h1>PulseGuard</h1>
        <p className="subtitle">
          Universal SEP-40 Multi-Oracle Aggregator &amp; Fail-Closed Circuit Breaker unifying{" "}
          <strong>Chainlink</strong>, <strong>RedStone</strong>, and <strong>Reflector</strong> on
          Soroban. Built to eliminate single-oracle exploits like the Feb 2026 $10.8M YieldBlox
          incident.
        </p>
        <div className="meta-row">
          <a
            className="pill-link"
            href={`https://lab.stellar.org/r/testnet/contract/${env.VITE_CONTRACT_ID}`}
            target="_blank"
            rel="noreferrer"
          >
            Contract: {env.VITE_CONTRACT_ID.slice(0, 10)}...{env.VITE_CONTRACT_ID.slice(-6)}
          </a>
          <button className="btn-secondary" onClick={() => void refreshAll()} disabled={loading}>
            {loading ? "Querying Testnet..." : "Refresh Live Feeds"}
          </button>
        </div>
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
        </section>
      )}

      <section className="panel attack-panel">
        <div className="panel-head">
          <h2>On-Chain Attack Simulator (Read-Only)</h2>
          <span className="muted">
            Executes live <code>simulate_attack()</code> on Stellar Testnet against real feeds
          </span>
        </div>

        <div className="controls">
          <label>
            Compromised Oracle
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
            className="btn-danger"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("spike")}
          >
            {simLoading ? "Simulating..." : `Replay ${attackMultiplier}× YieldBlox Spike`}
          </button>
          <button
            className="btn-secondary"
            disabled={simLoading || !activeQuote}
            onClick={() => void runAttackSimulation("stale")}
          >
            Simulate Stale Feed
          </button>
        </div>

        {simResult && (
          <div className="sim-box">
            <div className="sim-verdict">
              <span className={`status-pill ${simResult.circuitOpen ? "pill-danger" : "pill-ok"}`}>
                {simResult.circuitOpen
                  ? `CIRCUIT TRIPPED (${simResult.tripReason}) — SEP-40 RETURNS None`
                  : `ATTACK ISOLATED — MEDIAN SAFE (${simResult.healthyCount}/${simResult.configuredCount} QUORUM)`}
              </span>
              <strong className="num">
                Output Price: {formatFixedPrice(simResult.price, simResult.decimals)}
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

      <section className="panel">
        <h2>Drop-In SEP-40 Integration (Blend v2.1 / Templar / DeFindex)</h2>
        <pre className="code-block">{`// Zero contract rewrites: point any SEP-40 consumer at PulseGuard
let sep40 = Sep40Client::new(&env, &pulseguard_contract_id);
let price_data = sep40.lastprice(&Asset::Other(symbol_short!("BTC")))
    .expect("fail-closed: circuit breaker open");`}</pre>
      </section>
    </div>
  );
}
