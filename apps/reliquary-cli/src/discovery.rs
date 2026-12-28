use crate::history::{HistoricalActivity, inspect_address_history};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityCounters {
    pub transactions_count: String,
    pub token_transfers_count: String,
    pub gas_usage_count: String,
    pub validations_count: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenHolding {
    pub token_contract: Option<String>,
    pub name: Option<String>,
    pub symbol: Option<String>,
    pub decimals: Option<String>,
    pub token_type: Option<String>,
    pub raw_balance: String,
    pub exchange_rate: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryRecord {
    pub contract_name: Option<String>,
    pub explorer_verified: Option<String>,
    pub activity_counters: ActivityCounters,
    pub token_holdings: Vec<TokenHolding>,
    pub token_holdings_truncated: bool,
    pub historical_activity: HistoricalActivity,
    pub candidate: AssetCandidate,
}

#[derive(Debug, Deserialize)]
struct ContractEntry {
    address: String,
    #[serde(rename = "contractName")]
    contract_name: Option<String>,
    verified: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenPage {
    items: Vec<TokenBalanceItem>,
    next_page_params: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct TokenBalanceItem {
    value: String,
    token: Option<TokenMetadata>,
}

#[derive(Debug, Deserialize)]
struct TokenMetadata {
    address_hash: Option<String>,
    name: Option<String>,
    symbol: Option<String>,
    decimals: Option<String>,
    #[serde(rename = "type")]
    token_type: Option<String>,
    exchange_rate: Option<String>,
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

async fn explorer_get<T: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    url: &str,
    api_key: &str,
) -> Result<T> {
    client
        .get(url)
        .bearer_auth(api_key)
        .send()
        .await
        .with_context(|| format!("explorer request failed: {url}"))?
        .error_for_status()?
        .json()
        .await
        .with_context(|| format!("invalid explorer response: {url}"))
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

/// Discover verified contracts, then enrich them with pinned RPC observations,
/// indexed activity counters, and one page of ERC-20 holdings.
pub struct DiscoveryConfig<'a> {
    pub rpc_url: &'a str,
    pub api_url: &'a str,
    pub rest_api_url: &'a str,
    pub api_key: &'a str,
    pub chain_id: &'a str,
    pub pages: u32,
    pub page_size: u32,
    pub history_pages: u32,
}

pub async fn discover(config: DiscoveryConfig<'_>) -> Result<Vec<DiscoveryRecord>> {
    let DiscoveryConfig {
        rpc_url,
        api_url,
        rest_api_url,
        api_key,
        chain_id,
        pages,
        page_size,
        history_pages,
    } = config;

    if pages == 0 || page_size == 0 || page_size > 100 || history_pages == 0 {
        bail!("pages and history-pages must be >= 1; page-size must be between 1 and 100");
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

        let counters_url = format!(
            "{}/{}/api/v2/addresses/{}/counters",
            rest_api_url.trim_end_matches('/'),
            chain_id,
            entry.address
        );
        let activity_counters: ActivityCounters =
            explorer_get(&client, &counters_url, api_key).await?;

        let tokens_url = format!(
            "{}/{}/api/v2/addresses/{}/tokens?type=ERC-20&items_count=100",
            rest_api_url.trim_end_matches('/'),
            chain_id,
            entry.address
        );
        let token_page: TokenPage = explorer_get(&client, &tokens_url, api_key).await?;
        let token_holdings: Vec<TokenHolding> = token_page
            .items
            .into_iter()
            .map(|item| TokenHolding {
                token_contract: item
                    .token
                    .as_ref()
                    .and_then(|token| token.address_hash.clone()),
                name: item.token.as_ref().and_then(|token| token.name.clone()),
                symbol: item.token.as_ref().and_then(|token| token.symbol.clone()),
                decimals: item.token.as_ref().and_then(|token| token.decimals.clone()),
                token_type: item
                    .token
                    .as_ref()
                    .and_then(|token| token.token_type.clone()),
                raw_balance: item.value,
                exchange_rate: item.token.and_then(|token| token.exchange_rate),
            })
            .collect();
        let token_holdings_truncated = token_page.next_page_params.is_some();

        let historical_activity = inspect_address_history(
            &client,
            rest_api_url,
            api_key,
            chain_id,
            &entry.address,
            history_pages,
        )
        .await?;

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
        candidate.evidence.push(Evidence {
            kind: "explorer_activity_counters".into(),
            source: counters_url,
            observed_value: format!(
                "transactions={}; token_transfers={}; gas_usage={}",
                activity_counters.transactions_count,
                activity_counters.token_transfers_count,
                activity_counters.gas_usage_count
            ),
            block_reference: None,
            note: "Explorer-indexed lifetime counters. These are not a last-activity timestamp and do not establish inactivity.".into(),
        });
        candidate.evidence.push(Evidence {
            kind: "explorer_token_holdings".into(),
            source: tokens_url,
            observed_value: format!(
                "{} ERC-20 holding(s) returned; more_pages={token_holdings_truncated}",
                token_holdings.len()
            ),
            block_reference: None,
            note: "Explorer-indexed token balances, in each token's smallest unit. First page only; values and metadata require independent verification.".into(),
        });
        candidate.evidence.push(Evidence {
            kind: "explorer_historical_activity".into(),
            source: format!(
                "{}/{}/api/v2/addresses/{}",
                rest_api_url.trim_end_matches('/'),
                chain_id,
                candidate.address
            ),
            observed_value: format!(
                "latest={}; oldest={}; transactions={}; internal_transactions={}; token_transfers={}; native_balance_changes={}; complete={}",
                historical_activity.latest_observed_activity.as_deref().unwrap_or("unknown"),
                historical_activity.oldest_observed_activity.as_deref().unwrap_or("unknown"),
                historical_activity.transactions.records_observed,
                historical_activity.internal_transactions.records_observed,
                historical_activity.token_transfers.records_observed,
                historical_activity.native_flows.balance_changes.records_observed,
                historical_activity.history_complete
            ),
            block_reference: None,
            note: "Explorer-indexed, paginated history. Completeness is only relative to the configured page cap; if any feed has another page, history is incomplete. Latest observed timestamp is not proof that no later unindexed activity exists.".into(),
        });
        records.push(DiscoveryRecord {
            contract_name: entry.contract_name,
            explorer_verified: entry.verified,
            activity_counters,
            token_holdings,
            token_holdings_truncated,
            historical_activity,
            candidate,
        });
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_activity_counter_response() {
        let counters: ActivityCounters = serde_json::from_value(json!({
            "transactions_count": "12",
            "token_transfers_count": "4",
            "gas_usage_count": "9",
            "validations_count": "0"
        }))
        .unwrap();

        assert_eq!(counters.transactions_count, "12");
        assert_eq!(counters.token_transfers_count, "4");
    }

    #[test]
    fn parses_erc20_balance_page_and_pagination_marker() {
        let page: TokenPage = serde_json::from_value(json!({
            "items": [{
                "value": "2500000",
                "token": {
                    "address_hash": "0x0000000000000000000000000000000000000001",
                    "name": "Example Token",
                    "symbol": "EXT",
                    "decimals": "6",
                    "type": "ERC-20",
                    "exchange_rate": "1.25"
                }
            }],
            "next_page_params": {"id": 123, "value": "2500000"}
        }))
        .unwrap();

        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].value, "2500000");
        assert_eq!(
            page.items[0]
                .token
                .as_ref()
                .and_then(|token| token.symbol.as_deref()),
            Some("EXT")
        );
        assert!(page.next_page_params.is_some());
    }
}
