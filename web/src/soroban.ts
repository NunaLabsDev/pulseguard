import {
  Account,
  Address,
  BASE_FEE,
  Contract,
  Keypair,
  TransactionBuilder,
  nativeToScVal,
  rpc,
  scValToNative,
  xdr,
} from "@stellar/stellar-sdk";
import type { AppEnv } from "./env";

export type AssetSymbol = "BTC" | "ETH" | "XLM" | "USDC";

export const XLM_SAC_TESTNET = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC";
export const USDC_SAC_TESTNET = "CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA";

export interface SourceReadingView {
  label: string;
  contract: string;
  rawPrice: bigint;
  normalizedPrice: bigint;
  timestamp: number;
  ageSecs: number;
  status: string;
}

export interface GuardedQuoteView {
  asset: AssetSymbol;
  price: bigint;
  timestamp: number;
  decimals: number;
  spreadBps: number;
  healthyCount: number;
  configuredCount: number;
  circuitOpen: boolean;
  tripReason: string;
  readings: SourceReadingView[];
}

export interface AssetPolicyView {
  maxStalenessSecs: number;
  maxDeviationBps: number;
  minQuorum: number;
  minPrice: bigint;
  maxPrice: bigint;
}

export interface PriceDataView {
  price: bigint;
  timestamp: number;
}

export interface AttackOverrideInput {
  sourceIdx: number;
  spoofedPrice14: bigint;
  spoofedAgeSecs: number;
}

export interface YieldBloxComparisonView {
  collateralAmount: bigint;
  spoofedPrice: bigint;
  guardedPrice: bigint;
  priceDecimals: number;
  circuitOpen: boolean;
  tripReason: string;
  unguardedMaxBorrowUsd: bigint;
  guardedMaxBorrowUsd: bigint;
  exploitPreventedUsd: bigint;
}

export function isTestnetEnv(env: AppEnv): boolean {
  return env.VITE_NETWORK_PASSPHRASE.includes("Test SDF");
}

const rpcServerCache = new Map<string, rpc.Server>();

function getRpcServer(rpcUrl: string): rpc.Server {
  let cached = rpcServerCache.get(rpcUrl);
  if (!cached) {
    cached = new rpc.Server(rpcUrl);
    rpcServerCache.set(rpcUrl, cached);
  }
  return cached;
}

function buildAssetScVal(sym: AssetSymbol): xdr.ScVal {
  return xdr.ScVal.scvVec([
    xdr.ScVal.scvSymbol("Other"),
    xdr.ScVal.scvSymbol(sym),
  ]);
}

function buildStellarAssetScVal(sacAddress: string): xdr.ScVal {
  return xdr.ScVal.scvVec([
    xdr.ScVal.scvSymbol("Stellar"),
    new Address(sacAddress).toScVal(),
  ]);
}

function normalizeStatus(raw: unknown): string {
  if (typeof raw === "string") return raw;
  if (Array.isArray(raw) && typeof raw[0] === "string") return raw[0];
  return "Unknown";
}

function toBigInt(val: unknown): bigint {
  if (typeof val === "bigint") return val;
  if (typeof val === "number" || typeof val === "string") return BigInt(val);
  return 0n;
}

function parseQuote(asset: AssetSymbol, raw: Record<string, unknown>): GuardedQuoteView {
  const readingsRaw = Array.isArray(raw.readings) ? raw.readings : [];
  const readings: SourceReadingView[] = readingsRaw.map((item) => {
    const r = item as Record<string, unknown>;
    return {
      label: String(r.label ?? "?"),
      contract: String(r.contract ?? ""),
      rawPrice: toBigInt(r.raw_price),
      normalizedPrice: toBigInt(r.normalized_price),
      timestamp: Number(r.timestamp ?? 0),
      ageSecs: Number(r.age_secs ?? 0),
      status: normalizeStatus(r.status),
    };
  });

  return {
    asset,
    price: toBigInt(raw.price),
    timestamp: Number(raw.timestamp ?? 0),
    decimals: Number(raw.decimals ?? 14),
    spreadBps: Number(raw.spread_bps ?? 0),
    healthyCount: Number(raw.healthy_count ?? 0),
    configuredCount: Number(raw.configured_count ?? 0),
    circuitOpen: Boolean(raw.circuit_open),
    tripReason: String(raw.trip_reason ?? "UNKNOWN"),
    readings,
  };
}

async function simulateRead(
  env: AppEnv,
  contractId: string,
  method: string,
  args: xdr.ScVal[],
): Promise<unknown> {
  const server = getRpcServer(env.VITE_RPC_URL);
  const contract = new Contract(contractId);
  const dummyAccount = new Account(env.VITE_SIM_SOURCE, "0");

  const tx = new TransactionBuilder(dummyAccount, {
    fee: BASE_FEE,
    networkPassphrase: env.VITE_NETWORK_PASSPHRASE,
  })
    .addOperation(contract.call(method, ...args))
    .setTimeout(30)
    .build();

  const sim = await server.simulateTransaction(tx);
  if (!rpc.Api.isSimulationSuccess(sim) || !sim.result?.retval) {
    const errMsg = rpc.Api.isSimulationError(sim) ? sim.error : "Simulation failed";
    throw new Error(errMsg);
  }
  return scValToNative(sim.result.retval);
}

export async function fetchGuardedQuote(
  env: AppEnv,
  asset: AssetSymbol,
): Promise<GuardedQuoteView> {
  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "guarded_quote", [
    buildAssetScVal(asset),
  ])) as Record<string, unknown>;
  return parseQuote(asset, raw);
}

export async function fetchAssetPolicy(
  env: AppEnv,
  asset: AssetSymbol,
): Promise<AssetPolicyView> {
  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "get_config", [
    buildAssetScVal(asset),
  ])) as Record<string, unknown>;
  const policy = (raw.policy ?? {}) as Record<string, unknown>;
  return {
    maxStalenessSecs: Number(policy.max_staleness_secs ?? 0),
    maxDeviationBps: Number(policy.max_deviation_bps ?? 0),
    minQuorum: Number(policy.min_quorum ?? 0),
    minPrice: toBigInt(policy.min_price),
    maxPrice: toBigInt(policy.max_price),
  };
}

export async function fetchCrossRateBtcXlm(env: AppEnv): Promise<PriceDataView | null> {
  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "x_last_price", [
    buildAssetScVal("BTC"),
    buildAssetScVal("XLM"),
  ])) as Record<string, unknown> | null;
  if (!raw) return null;
  return {
    price: toBigInt(raw.price),
    timestamp: Number(raw.timestamp ?? 0),
  };
}

export async function fetchStellarSacLastPrice(
  env: AppEnv,
  sacAddress: string,
): Promise<PriceDataView | null> {
  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "lastprice", [
    buildStellarAssetScVal(sacAddress),
  ])) as Record<string, unknown> | null;
  if (!raw) return null;
  return {
    price: toBigInt(raw.price),
    timestamp: Number(raw.timestamp ?? 0),
  };
}

export async function simulateAttackOnChain(
  env: AppEnv,
  asset: AssetSymbol,
  sourceIdx: number,
  spoofedPrice14: bigint,
  spoofedAgeSecs: number,
): Promise<GuardedQuoteView> {
  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "simulate_attack", [
    buildAssetScVal(asset),
    nativeToScVal(sourceIdx, { type: "u32" }),
    nativeToScVal(spoofedPrice14, { type: "i128" }),
    nativeToScVal(BigInt(spoofedAgeSecs), { type: "u64" }),
  ])) as Record<string, unknown>;
  return parseQuote(asset, raw);
}

export async function simulateMultiAttackOnChain(
  env: AppEnv,
  asset: AssetSymbol,
  overrides: AttackOverrideInput[],
): Promise<GuardedQuoteView> {
  // Soroban struct map keys MUST be sorted alphabetically: source_idx, spoofed_age_secs, spoofed_price
  const vecVal = xdr.ScVal.scvVec(
    overrides.map((ov) =>
      xdr.ScVal.scvMap([
        new xdr.ScMapEntry({
          key: xdr.ScVal.scvSymbol("source_idx"),
          val: nativeToScVal(ov.sourceIdx, { type: "u32" }),
        }),
        new xdr.ScMapEntry({
          key: xdr.ScVal.scvSymbol("spoofed_age_secs"),
          val: nativeToScVal(BigInt(ov.spoofedAgeSecs), { type: "u64" }),
        }),
        new xdr.ScMapEntry({
          key: xdr.ScVal.scvSymbol("spoofed_price"),
          val: nativeToScVal(ov.spoofedPrice14, { type: "i128" }),
        }),
      ]),
    ),
  );

  const raw = (await simulateRead(env, env.VITE_CONTRACT_ID, "simulate_multi_attack", [
    buildAssetScVal(asset),
    vecVal,
  ])) as Record<string, unknown>;
  return parseQuote(asset, raw);
}

export async function fetchYieldBloxComparison(
  env: AppEnv,
  collateralAmount7: bigint,
  spoofedPrice14: bigint,
): Promise<YieldBloxComparisonView> {
  const raw = (await simulateRead(
    env,
    env.VITE_LENDING_DEMO_CONTRACT_ID,
    "simulate_yieldblox_comparison",
    [
      nativeToScVal(collateralAmount7, { type: "i128" }),
      nativeToScVal(spoofedPrice14, { type: "i128" }),
    ],
  )) as Record<string, unknown>;

  return {
    collateralAmount: toBigInt(raw.collateral_amount),
    spoofedPrice: toBigInt(raw.spoofed_price),
    guardedPrice: toBigInt(raw.guarded_price),
    priceDecimals: Number(raw.price_decimals ?? 14),
    circuitOpen: Boolean(raw.circuit_open),
    tripReason: String(raw.trip_reason ?? "NONE"),
    unguardedMaxBorrowUsd: toBigInt(raw.unguarded_max_borrow_usd),
    guardedMaxBorrowUsd: toBigInt(raw.guarded_max_borrow_usd),
    exploitPreventedUsd: toBigInt(raw.exploit_prevented_usd),
  };
}

export async function submitLiveRecordQuoteTestnet(
  env: AppEnv,
  asset: AssetSymbol,
): Promise<{ hash: string }> {
  if (!isTestnetEnv(env)) {
    throw new Error("Live ephemeral record_quote button is strictly disabled outside Stellar Testnet.");
  }

  const kp = Keypair.random();
  const fundRes = await fetch(`https://friendbot.stellar.org/?addr=${encodeURIComponent(kp.publicKey())}`);
  if (!fundRes.ok) {
    throw new Error(`Friendbot funding failed (HTTP ${fundRes.status})`);
  }

  const server = getRpcServer(env.VITE_RPC_URL);
  const account = await server.getAccount(kp.publicKey());
  const contract = new Contract(env.VITE_CONTRACT_ID);

  const tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: env.VITE_NETWORK_PASSPHRASE,
  })
    .addOperation(contract.call("record_quote", buildAssetScVal(asset)))
    .setTimeout(60)
    .build();

  const prepared = await server.prepareTransaction(tx);
  prepared.sign(kp);

  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") {
    throw new Error("Failed to submit record_quote transaction to Testnet RPC");
  }

  const deadline = Date.now() + 25_000;
  while (Date.now() < deadline) {
    const status = await server.getTransaction(sent.hash);
    if (status.status === "SUCCESS") {
      return { hash: sent.hash };
    }
    if (status.status === "FAILED") {
      throw new Error(`record_quote failed on-chain (tx ${sent.hash})`);
    }
    await new Promise((resolve) => setTimeout(resolve, 1500));
  }

  return { hash: sent.hash };
}

export function formatFixedPrice(value: bigint, decimals: number): string {
  if (value <= 0n) return "$0.00";
  const scale = 10n ** BigInt(decimals);
  const whole = value / scale;
  const frac = (value % scale).toString().padStart(decimals, "0");
  const precision = whole >= 100n ? 2 : whole >= 1n ? 4 : 6;
  return `$${whole.toLocaleString("en-US")}.${frac.slice(0, precision)}`;
}

export function formatFixedNumber(value: bigint, decimals: number, unit?: string): string {
  if (value <= 0n) return unit ? `0 ${unit}` : "0";
  const scale = 10n ** BigInt(decimals);
  const whole = value / scale;
  const frac = (value % scale).toString().padStart(decimals, "0");
  const precision = whole >= 100n ? 2 : 4;
  const num = `${whole.toLocaleString("en-US")}.${frac.slice(0, precision)}`;
  return unit ? `${num} ${unit}` : num;
}
