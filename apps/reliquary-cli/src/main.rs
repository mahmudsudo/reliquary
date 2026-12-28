mod discovery;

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
    /// Discover explorer-indexed verified contracts and check their current native balances.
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
        /// Maximum pages to fetch.
        #[arg(long, default_value_t = 1)]
        pages: u32,
        /// Contracts per page (1-100).
        #[arg(long, default_value_t = 20)]
        page_size: u32,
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
            pages,
            page_size,
            json: as_json,
        } => {
            let records =
                discovery::discover(&rpc_url, &api_url, &api_key, &chain_id, pages, page_size)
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
                        "{}  {}  balance={}  code={} bytes  status={:?}",
                        c.address,
                        record.contract_name.as_deref().unwrap_or("(unnamed)"),
                        c.native_balance_wei,
                        c.bytecode_bytes,
                        c.status
                    );
                }
                println!();
                println!("Important: this is a discovery queue, not a list of recoverable assets.");
                println!(
                    "Explorer verification and a current balance do not prove inactivity, ownership, or a valid claim path."
                );
                println!("Read-only checks only; no transaction was signed or broadcast.");
            }
        }
    }
    Ok(())
}
