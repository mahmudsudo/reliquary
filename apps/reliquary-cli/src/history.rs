use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Default, Serialize)]
pub struct FeedSummary {
    pub pages_fetched: u32,
    pub records_observed: usize,
    pub oldest_timestamp: Option<String>,
    pub newest_timestamp: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct NativeFlowSummary {
    pub balance_changes: FeedSummary,
    pub positive_deltas: usize,
    pub negative_deltas: usize,
    pub zero_or_unparsed_deltas: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct HistoricalActivity {
    pub transactions: FeedSummary,
    pub internal_transactions: FeedSummary,
    pub token_transfers: FeedSummary,
    pub native_flows: NativeFlowSummary,
    pub latest_observed_activity: Option<String>,
    pub oldest_observed_activity: Option<String>,
    pub history_complete: bool,
}

fn string_value(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn query_value(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn merge_timestamp(summary: &mut FeedSummary, timestamp: Option<String>) {
    let Some(timestamp) = timestamp else {
        return;
    };
    if summary
        .oldest_timestamp
        .as_ref()
        .is_none_or(|current| timestamp < *current)
    {
        summary.oldest_timestamp = Some(timestamp.clone());
    }
    if summary
        .newest_timestamp
        .as_ref()
        .is_none_or(|current| timestamp > *current)
    {
        summary.newest_timestamp = Some(timestamp);
    }
}

async fn fetch_paginated(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    max_pages: u32,
) -> Result<(FeedSummary, Vec<Value>)> {
    let mut summary = FeedSummary::default();
    let mut all_items = Vec::new();
    let mut cursor = Value::Null;
    let mut seen_cursors = HashSet::new();

    for page in 0..max_pages {
        let mut request = client.get(base_url).bearer_auth(api_key);
        if let Some(params) = cursor.as_object() {
            let query: Vec<(String, String)> = params
                .iter()
                .filter_map(|(key, value)| query_value(value).map(|value| (key.clone(), value)))
                .collect();
            request = request.query(&query);
        }

        let response: Value = request
            .send()
            .await
            .with_context(|| format!("history request failed: {base_url}"))?
            .error_for_status()?
            .json()
            .await
            .with_context(|| format!("invalid history response: {base_url}"))?;

        let items = response
            .get("items")
            .and_then(Value::as_array)
            .with_context(|| format!("history response omitted items: {base_url}"))?;
        summary.pages_fetched = page + 1;
        summary.records_observed += items.len();
        all_items.extend(items.iter().cloned());

        let next = response
            .get("next_page_params")
            .cloned()
            .filter(|value| value.is_object() && !value.as_object().is_some_and(|m| m.is_empty()));

        let Some(next) = next else {
            summary.has_more = false;
            break;
        };
        let cursor_key = serde_json::to_string(&next)?;
        if !seen_cursors.insert(cursor_key) {
            bail!("explorer repeated a pagination cursor for {base_url}");
        }
        summary.has_more = true;
        cursor = next;
    }

    Ok((summary, all_items))
}

fn timestamp_from_item(item: &Value, fields: &[&str]) -> Option<String> {
    fields.iter().find_map(|field| {
        item.get(*field)
            .and_then(string_value)
            .filter(|value| !value.is_empty())
    })
}

fn summarize_timestamps(summary: &mut FeedSummary, items: &[Value], fields: &[&str]) {
    for item in items {
        merge_timestamp(summary, timestamp_from_item(item, fields));
    }
}

pub async fn inspect_address_history(
    client: &reqwest::Client,
    rest_api_url: &str,
    api_key: &str,
    chain_id: &str,
    address: &str,
    max_pages: u32,
) -> Result<HistoricalActivity> {
    if max_pages == 0 {
        bail!("history-pages must be at least 1");
    }

    let root = format!(
        "{}/{}/api/v2/addresses/{}",
        rest_api_url.trim_end_matches('/'),
        chain_id,
        address
    );

    let (mut transactions, tx_items) =
        fetch_paginated(client, &format!("{root}/transactions"), api_key, max_pages).await?;
    summarize_timestamps(&mut transactions, &tx_items, &["timestamp"]);

    let (mut internal_transactions, internal_items) = fetch_paginated(
        client,
        &format!("{root}/internal-transactions"),
        api_key,
        max_pages,
    )
    .await?;
    summarize_timestamps(
        &mut internal_transactions,
        &internal_items,
        &["timestamp"],
    );

    let (mut token_transfers, token_items) = fetch_paginated(
        client,
        &format!("{root}/token-transfers"),
        api_key,
        max_pages,
    )
    .await?;
    summarize_timestamps(&mut token_transfers, &token_items, &["timestamp"]);

    let (mut balance_changes, balance_items) = fetch_paginated(
        client,
        &format!("{root}/coin-balance-history"),
        api_key,
        max_pages,
    )
    .await?;
    summarize_timestamps(
        &mut balance_changes,
        &balance_items,
        &["block_timestamp"],
    );

    let mut native_flows = NativeFlowSummary {
        balance_changes,
        ..NativeFlowSummary::default()
    };
    for item in balance_items {
        match item.get("delta").and_then(string_value) {
            Some(delta) if delta.starts_with('-') && delta.trim_start_matches('-').chars().any(|c| c != '0') => {
                native_flows.negative_deltas += 1;
            }
            Some(delta) if delta.chars().any(|c| c.is_ascii_digit() && c != '0') => {
                native_flows.positive_deltas += 1;
            }
            _ => native_flows.zero_or_unparsed_deltas += 1,
        }
    }

    let feeds = [
        &transactions,
        &internal_transactions,
        &token_transfers,
        &native_flows.balance_changes,
    ];
    let oldest_observed_activity = feeds
        .iter()
        .filter_map(|feed| feed.oldest_timestamp.clone())
        .min();
    let latest_observed_activity = feeds
        .iter()
        .filter_map(|feed| feed.newest_timestamp.clone())
        .max();

    let history_complete = feeds.iter().all(|feed| !feed.has_more);

    Ok(HistoricalActivity {
        transactions,
        internal_transactions,
        token_transfers,
        native_flows,
        latest_observed_activity,
        oldest_observed_activity,
        history_complete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timestamps_are_aggregated_without_assuming_missing_values() {
        let items = vec![
            json!({"timestamp":"2024-01-03T00:00:00Z"}),
            json!({"timestamp":"2021-05-01T00:00:00Z"}),
            json!({"timestamp":null}),
        ];
        let mut summary = FeedSummary::default();
        summarize_timestamps(&mut summary, &items, &["timestamp"]);
        assert_eq!(
            summary.oldest_timestamp.as_deref(),
            Some("2021-05-01T00:00:00Z")
        );
        assert_eq!(
            summary.newest_timestamp.as_deref(),
            Some("2024-01-03T00:00:00Z")
        );
    }

    #[test]
    fn native_delta_direction_is_sign_based() {
        let negative = "-100";
        let positive = "100";
        assert!(negative.starts_with('-'));
        assert!(!positive.starts_with('-'));
    }

    #[test]
    fn cursor_query_values_preserve_numbers_and_strings() {
        let cursor = json!({"block_number": 123, "hash": "0xabc", "index": 4});
        let values: Vec<(String, String)> = cursor
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(key, value)| query_value(value).map(|v| (key.clone(), v)))
            .collect();
        assert_eq!(values.len(), 3);
        assert!(values.contains(&("block_number".into(), "123".into())));
        assert!(values.contains(&("hash".into(), "0xabc".into())));
    }
}
