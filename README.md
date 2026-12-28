# Reliquary

**Cross-chain stranded-asset intelligence.** Discover overlooked on-chain balances, reconstruct their history, identify claim authority, and verify legitimate recovery paths.

Reliquary is not a private-key hunting tool. Inactivity, public lost-key statements, and contract balances do not prove that funds are ownerless. The first release is read-only.

## Current implementation

The first vertical slice is an EVM JSON-RPC inspector. It reads chain ID, latest block number, native balance, and deployed runtime bytecode length. It emits a structured candidate with evidence provenance.

It does not infer historical inactivity, token balances, ownership, or recoverability from these observations.

## Quick start

Requirements: stable Rust.

```bash
cargo test --workspace
cargo run -p reliquary-cli -- inspect \
  --rpc-url "$RELIQUARY_RPC_URL" \
  --address 0x0000000000000000000000000000000000000000 \
  --json
```

Alternatively, set `RELIQUARY_RPC_URL` and omit `--rpc-url`.

## Workspace

- `reliquary-core`: domain types, evidence records, conservative classifications.
- `reliquary-cli`: read-only EVM JSON-RPC inspection.

## Recovery classification

A balance is not a recovery opportunity by itself. Findings progress through discovered, balance verified, recovery mechanism identified, authority established, and recovery validated. Unknown authority stays unknown. A successful RPC response is provider-reported evidence, not a cryptographic proof.

## Safety boundaries

- No private-key discovery, guessing, cracking, or wallet takeover.
- No unauthorized transfers or automated sweeping.
- No signing or broadcasting transactions.
- No assertion that dormant funds are abandoned or ownerless.
- Recovery analysis must identify the entitled claimant and actual authorization rules.

## Roadmap

1. EVM historical activity and token-balance adapters.
2. ABI/source and bytecode-assisted function classification.
3. Claim-authority analysis for owners, beneficiaries, admins and governance.
4. Reproducible evidence bundles and independent source corroboration.
5. Solana account/program adapter.
6. Candidate ranking by evidence quality and legitimate recoverability, not raw balance alone.

## License

MIT
