use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use reliquary_core::AssetCandidate;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(name = "reliquary", about = "Read-only stranded-asset discovery and forensic inspection")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Inspect an EVM address using a JSON-RPC endpoint.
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
    response.get("result").cloned().with_context(|| format!("missing result for {method}"))
}

fn validate_address(address: &str) -> Result<()> {
    let raw = address.strip_prefix("0x").context("address must start with 0x")?;
    if raw.len() != 40 || hex::decode(raw).is_err() {
        bail!("address must contain exactly 20 hexadecimal bytes");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Inspect { rpc_url, address, json: as_json } => {
            validate_address(&address)?;
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()?;

            let chain_id = rpc(&client, &rpc_url, "eth_chainId", json!([])).await?;
            let block = rpc(&client, &rpc_url, "eth_blockNumber", json!([])).await?;
            let balance = rpc(&client, &rpc_url, "eth_getBalance", json!([address, "latest"])).await?;
            let code = rpc(&client, &rpc_url, "eth_getCode", json!([address, "latest"])).await?;

            let chain_id = chain_id.as_str().context("eth_chainId was not a hex string")?.to_owned();
            let block = block.as_str().context("eth_blockNumber was not a hex string")?.to_owned();
            let balance = balance.as_str().context("eth_getBalance was not a hex string")?.to_owned();
            let code = code.as_str().context("eth_getCode was not a hex string")?;
            let bytecode_bytes = code.strip_prefix("0x").unwrap_or(code).len() / 2;

            let candidate = AssetCandidate::from_rpc(chain_id, address, balance, bytecode_bytes, block);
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
    }
    Ok(())
}
