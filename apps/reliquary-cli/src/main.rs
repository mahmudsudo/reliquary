mod discovery;
mod history;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use reliquary_core::AssetCandidate;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "reliquary",
    about = "Read-only stranded-asset discovery and forensic inspection"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Inspect one EVM address using a JSON-RPC endpoint.
    Inspect {
        /// JSON-RPC URL. May also be supplied through RELIQUARY_RPC_URL.
        #[arg(long, env = "RELIQUARY_RPC_URL")]
        rpc_url: String,
        /// EVM address (0x-prefixed, 20 bytes).
        #[arg(long)]
        address: String,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Discover verified contracts, activity counters, and ERC-20 holdings.
    Discover {
        /// EVM JSON-RPC URL. May also be supplied through RELIQUARY_RPC_URL.
        #[arg(long, env = "RELIQUARY_RPC_URL")]
        rpc_url: String,
        /// Blockscout API key. May also be supplied through BLOCKSCOUT_API_KEY.
        #[arg(long, env = "BLOCKSCOUT_API_KEY")]
        api_key: String,
        /// Chain ID in decimal (Ethereum=1, Base=8453, BNB Chain=56).
        #[arg(long)]
        chain_id: String,
        /// Blockscout-compatible Etherscan API endpoint.
        #[arg(long, default_value = "https://api.blockscout.com/v2/api")]
        api_url: String,
        /// Blockscout REST API base URL.
        #[arg(long, default_value = "https://api.blockscout.com")]
        rest_api_url: String,
        /// Maximum pages of verified contracts to fetch.
        #[arg(long, default_value_t = 1)]
        pages: u32,
        /// Contracts per page (1-100).
        #[arg(long, default_value_t = 20)]
        page_size: u32,
        /// Maximum pages fetched per historical activity feed.
        #[arg(long, default_value_t = 2)]
        history_pages: u32,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
}

async fn rpc(client: &reqwest::Client, url: &str, method: &str, params: Value) -> Result<Value> {
    let response: Value = client
        .post(url)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .send()
        .await
        .with_context(|| format!("request failed for {method}"))?
        .error_for_status()?
        .json()
        .await
        .with_context(|| format!("invalid JSON-RPC response for {method}"))?;

    if let Some(error) = response.get("error") {
        bail!("JSON-RPC {method} error: {error}");
    }
    response
        .get("result")
        .cloned()
        .with_context(|| format!("missing result for {method}"))
}

fn validate_address(address: &str) -> Result<()> {
    let raw = address
        .strip_prefix("0x")
        .context("address must start with 0x")?;
    if raw.len() != 40 || hex::decode(raw).is_err() {
        bail!("address must contain exactly 20 hexadecimal bytes");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Inspect {
            rpc_url,
            address,
            json: as_json,
        } => {
            validate_address(&address)?;
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()?;

            let chain_id = rpc(&client, &rpc_url, "eth_chainId", json!([])).await?;
            let block = rpc(&client, &rpc_url, "eth_blockNumber", json!([])).await?;
            let chain_id = chain_id
                .as_str()
                .context("eth_chainId was not a hex string")?
                .to_owned();
            let block = block
                .as_str()
                .context("eth_blockNumber was not a hex string")?
                .to_owned();
            let balance = rpc(
                &client,
                &rpc_url,
                "eth_getBalance",
                json!([address, block.clone()]),
            )
            .await?;
            let code = rpc(
                &client,
                &rpc_url,
                "eth_getCode",
                json!([address, block.clone()]),
            )
            .await?;

            let balance = balance
                .as_str()
                .context("eth_getBalance was not a hex string")?
                .to_owned();
            let code = code.as_str().context("eth_getCode was not a hex string")?;
            let bytecode_bytes = code.strip_prefix("0x").unwrap_or(code).len() / 2;

            let candidate =
                AssetCandidate::from_rpc(chain_id, address, balance, bytecode_bytes, block);
            if as_json {
                println!("{}", serde_json::to_string_pretty(&candidate)?);
            } else {
                println!("RELIQUARY — EVM address inspection");
                println!("Address:        {}", candidate.address);
                println!("Chain ID:       {}", candidate.chain_id);
                println!("Block:          {}", candidate.observed_at_block);
                println!("Native balance: {} wei (hex)", candidate.native_balance_wei);
                println!("Runtime code:   {} bytes", candidate.bytecode_bytes);
                println!("Status:         {:?}", candidate.status);
                println!("Authority:      {:?}", candidate.authority);
                println!("Activity:       {}", candidate.activity_assessment);
                println!("Recovery:       {}", candidate.recovery_assessment);
                println!();
                println!("Read-only provider data. No transaction was signed or broadcast.");
            }
        }
        Commands::Discover {
            rpc_url,
            api_key,
            chain_id,
            api_url,
            rest_api_url,
            pages,
            page_size,
            history_pages,
            json: as_json,
        } => {
            let records = discovery::discover(discovery::DiscoveryConfig {
                rpc_url: &rpc_url,
                api_url: &api_url,
                rest_api_url: &rest_api_url,
                api_key: &api_key,
                chain_id: &chain_id,
                pages,
                page_size,
                history_pages,
            })
            .await?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&records)?);
            } else {
                println!("RELIQUARY — indexed contract discovery");
                println!("Chain ID: {} | candidates: {}", chain_id, records.len());
                println!("Explorer source: {}", api_url);
                println!();
                for record in &records {
                    let c = &record.candidate;
                    println!(
                        "{}  {}  native_balance={} wei  txs={}  token_transfers={}  erc20_holdings={}{}",
                        c.address,
                        record.contract_name.as_deref().unwrap_or("(unnamed)"),
                        c.native_balance_wei,
                        record.activity_counters.transactions_count,
                        record.activity_counters.token_transfers_count,
                        record.token_holdings.len(),
                        if record.token_holdings_truncated {
                            "+"
                        } else {
                            ""
                        }
                    );
                    for holding in &record.token_holdings {
                        println!(
                            "    token={}  raw_balance={}  decimals={}",
                            holding.symbol.as_deref().unwrap_or("(unknown)"),
                            holding.raw_balance,
                            holding.decimals.as_deref().unwrap_or("?")
                        );
                    }
                    let history = &record.historical_activity;
                    println!(
                        "    history: oldest={} latest={} txs={} internal={} token_transfers={} native_balance_changes={} complete={}",
                        history
                            .oldest_observed_activity
                            .as_deref()
                            .unwrap_or("unknown"),
                        history
                            .latest_observed_activity
                            .as_deref()
                            .unwrap_or("unknown"),
                        history.transactions.records_observed,
                        history.internal_transactions.records_observed,
                        history.token_transfers.records_observed,
                        history.native_flows.balance_changes.records_observed,
                        history.history_complete
                    );
                    println!(
                        "    native balance deltas: positive={} negative={} unparsed_or_zero={}",
                        history.native_flows.positive_deltas,
                        history.native_flows.negative_deltas,
                        history.native_flows.zero_or_unparsed_deltas
                    );
                }
                println!();
                println!("Important: this is a discovery queue, not a list of recoverable assets.");
                println!(
                    "Activity counters are lifetime counts, not last-activity dates. Token holdings are explorer-indexed first-page data."
                );
                println!(
                    "Neither balances, counters nor verified source code prove inactivity, ownership, or a valid claim path."
                );
                println!("Read-only checks only; no transaction was signed or broadcast.");
            }
        }
    }
    Ok(())
}
