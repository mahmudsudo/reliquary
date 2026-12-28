use anyhow::{Context, Result, bail};
use reliquary_core::{AssetCandidate, Evidence};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct ExplorerEnvelope {
    status: Option<String>,
    message: Option<String>,
    result: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryRecord {
    pub contract_name: Option<String>,
    pub explorer_verified: Option<String>,
    pub candidate: AssetCandidate,
}

#[derive(Debug, Deserialize)]
struct ContractEntry {
    address: String,
    #[serde(rename = "contractName")]
    contract_name: Option<String>,
    verified: Option<String>,
}

async fn rpc(client: &reqwest::Client, url: &str, method: &str, params: Value) -> Result<Value> {
    let response: Value = client
        .post(url)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .send()
        .await
        .with_context(|| format!("RPC request failed: {method}"))?
        .error_for_status()?
        .json()
        .await
        .with_context(|| format!("invalid JSON-RPC response: {method}"))?;
    if let Some(error) = response.get("error") {
        bail!("JSON-RPC {method} error: {error}");
    }
    response
        .get("result")
        .cloned()
        .with_context(|| format!("missing result: {method}"))
}

fn validate_address(address: &str) -> Result<()> {
    let raw = address
        .strip_prefix("0x")
        .context("explorer returned address without 0x prefix")?;
    if raw.len() != 40 || hex::decode(raw).is_err() {
        bail!("explorer returned malformed EVM address: {address}");
    }
    Ok(())
}

/// Discover verified contracts from a Blockscout-compatible Etherscan API, then
/// corroborate balance and runtime code at one pinned RPC block.
pub async fn discover(
    rpc_url: &str,
    api_url: &str,
    api_key: &str,
    chain_id: &str,
    pages: u32,
    page_size: u32,
) -> Result<Vec<DiscoveryRecord>> {
    if pages == 0 || page_size == 0 || page_size > 100 {
        bail!("pages must be >= 1 and page-size must be between 1 and 100");
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent(concat!("reliquary/", env!("CARGO_PKG_VERSION")))
        .build()?;

    let rpc_chain = rpc(&client, rpc_url, "eth_chainId", json!([])).await?;
    let rpc_chain = rpc_chain
        .as_str()
        .context("eth_chainId was not a hex string")?;
    let expected = format!(
        "0x{:x}",
        chain_id
            .parse::<u64>()
            .context("chain-id must be a decimal integer")?
    );
    if !rpc_chain.eq_ignore_ascii_case(&expected) {
        bail!("RPC chain mismatch: requested chain {chain_id}, endpoint reports {rpc_chain}");
    }
    let block = rpc(&client, rpc_url, "eth_blockNumber", json!([])).await?;
    let block = block
        .as_str()
        .context("eth_blockNumber was not a hex string")?
        .to_owned();

    let mut entries = Vec::new();
    for page in 1..=pages {
        let response: ExplorerEnvelope = client
            .get(api_url)
            .query(&[
                ("chain_id", chain_id.to_owned()),
                ("module", "contract".to_owned()),
                ("action", "listcontracts".to_owned()),
                ("page", page.to_string()),
                ("offset", page_size.to_string()),
                ("filter", "verified".to_owned()),
            ])
            .bearer_auth(api_key)
            .send()
            .await
            .context("Blockscout contract-list request failed")?
            .error_for_status()?
            .json()
            .await
            .context("invalid Blockscout response")?;

        if response.status.as_deref() != Some("1") {
            bail!(
                "Blockscout rejected contract-list request: {}",
                response
                    .message
                    .unwrap_or_else(|| "unknown API error".into())
            );
        }
        let result = response
            .result
            .context("Blockscout response omitted result")?;
        if result.is_null() || result.as_array().is_some_and(Vec::is_empty) {
            break;
        }
        let page_entries: Vec<ContractEntry> =
            serde_json::from_value(result).context("unexpected contract-list result schema")?;
        let count = page_entries.len();
        entries.extend(page_entries);
        if count < page_size as usize {
            break;
        }
    }

    let mut records = Vec::with_capacity(entries.len());
    for entry in entries {
        validate_address(&entry.address)?;
        let balance = rpc(
            &client,
            rpc_url,
            "eth_getBalance",
            json!([entry.address, block.clone()]),
        )
        .await?;
        let balance = balance
            .as_str()
            .context("eth_getBalance was not a hex string")?
            .to_owned();
        let code = rpc(
            &client,
            rpc_url,
            "eth_getCode",
            json!([entry.address, block.clone()]),
        )
        .await?;
        let code = code.as_str().context("eth_getCode was not a hex string")?;
        let bytecode_bytes = code.strip_prefix("0x").unwrap_or(code).len() / 2;

        let mut candidate = AssetCandidate::from_rpc(
            rpc_chain.to_owned(),
            entry.address,
            balance,
            bytecode_bytes,
            block.clone(),
        );
        candidate.evidence.push(Evidence {
            kind: "explorer_contract_index".into(),
            source: api_url.to_owned(),
            observed_value: format!(
                "name={}; verified={}",
                entry.contract_name.as_deref().unwrap_or("unknown"),
                entry.verified.as_deref().unwrap_or("unknown")
            ),
            block_reference: None,
            note: "Explorer-indexed contract metadata. Verification means source was submitted/matched by the explorer; it does not establish safety, activity, ownership, or recoverability.".into(),
        });
        records.push(DiscoveryRecord {
            contract_name: entry.contract_name,
            explorer_verified: entry.verified,
            candidate,
        });
    }
    Ok(records)
}
