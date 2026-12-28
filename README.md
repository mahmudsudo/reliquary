# Reliquary

**Cross-chain stranded-asset intelligence.** Discover overlooked on-chain balances, reconstruct their history, identify claim authority, and verify legitimate recovery paths.

Reliquary is not a private-key hunting tool. Inactivity, public lost-key statements, and contract balances do not prove that funds are ownerless. The first release is read-only.

## Current implementation

- `inspect`: inspect an EVM address using JSON-RPC (chain ID, block, native balance and runtime code).
- `discover`: enumerate explorer-indexed verified contracts through a Blockscout-compatible API, then enrich each candidate with a pinned native balance/code observation, indexed activity counters, a page of ERC-20 holdings, and bounded history from transactions, internal transactions, token transfers, and native balance changes.
- Structured JSON output preserves provider observations and conservative recovery classifications.

Discovery is intentionally a candidate-generation step. Activity counters are lifetime counts, not last-activity timestamps. Token holdings are explorer-indexed first-page data. Historical feeds follow Blockscout keyset cursors up to `--history-pages` per feed. The output reports oldest/newest observed timestamps, feed record counts, native balance-change direction counts, and whether more pages remain. `history_complete=true` means only that the configured feeds returned no further cursor; it is not proof that the explorer has indexed every chain event. The scanner does **not** yet enumerate every token page, inspect proxy/admin storage, decode claim functions, or establish legal/technical recovery authority. Explorer verification is not a security or ownership attestation.

## Quick start

Requirements: stable Rust.

Run the test suite:

```bash
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Inspect one address:

```bash
export RELIQUARY_RPC_URL="https://your-evm-rpc"
cargo run -p reliquary-cli -- inspect \
  --address 0x0000000000000000000000000000000000000000 \
  --json
```

Discover explorer-indexed verified contracts:

```bash
export RELIQUARY_RPC_URL="https://your-evm-rpc"
export BLOCKSCOUT_API_KEY="your-blockscout-api-key"

cargo run -p reliquary-cli -- discover \
  --chain-id 1 \
  --pages 2 \
  --page-size 20 \
  --history-pages 2 \
  --json
```

The default contract-list API is `https://api.blockscout.com/v2/api` and the default REST API base is `https://api.blockscout.com`. Override them with `--api-url` and `--rest-api-url` for another Blockscout-compatible deployment. The RPC endpoint must match the requested chain ID; Reliquary checks this before scanning. API access and supported chains depend on the provider and plan. Blockscout currently lists Base (8453) as requiring a paid plan on its hosted API, so use a suitable independent endpoint if you are keeping the experiment at zero cost.

For every discovered contract, the scanner performs two pinned read-only RPC calls (`eth_getBalance` and `eth_getCode`), plus explorer API requests for activity counters, the first 100 ERC-20 holdings, and up to `--history-pages` pages each from four historical feeds. That can generate a significant number of requests; keep both page limits conservative and respect provider rate limits.

## Workspace

- `reliquary-core`: domain types, evidence records, conservative classifications.
- `reliquary-cli`: read-only EVM JSON-RPC inspection and Blockscout-compatible discovery.

## Recovery classification

A balance is not a recovery opportunity by itself. Findings progress through discovered, balance verified, recovery mechanism identified, authority established, and recovery validated. Unknown authority stays unknown. A successful RPC response is provider-reported evidence, not a cryptographic proof.

## Safety boundaries

- No private-key discovery, guessing, cracking, or wallet takeover.
- No unauthorized transfers or automated sweeping.
- No signing or broadcasting transactions.
- No assertion that dormant funds are abandoned or ownerless.
- Recovery analysis must identify the entitled claimant and actual authorization rules.

## Roadmap

1. Complete token-balance pagination and independent cross-provider verification.
2. ABI/source and bytecode-assisted function classification.
3. Proxy, role, beneficiary, timelock and governance authority analysis.
4. Reproducible evidence bundles with block hashes, provider identity and independent corroboration.
5. Solana account/program adapter, followed by Bitcoin UTXO/script analysis.
6. Candidate ranking by evidence quality and legitimate recoverability, not raw balance alone.

## License

MIT
