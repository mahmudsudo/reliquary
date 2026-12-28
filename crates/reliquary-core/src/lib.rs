use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    Discovered,
    BalanceVerified,
    RecoveryMechanismIdentified,
    AuthorityEstablished,
    RecoveryValidated,
    NotRecoverable,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Owner,
    Beneficiary,
    Administrator,
    Governance,
    PermissionlessByDesign,
    Unknown,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetCandidate {
    pub chain_id: String,
    pub address: String,
    pub native_balance_wei: String,
    pub bytecode_bytes: usize,
    pub is_contract: bool,
    pub observed_at_block: String,
    pub status: CandidateStatus,
    pub authority: Authority,
    pub activity_assessment: String,
    pub recovery_assessment: String,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: String,
    pub source: String,
    pub observed_value: String,
    pub block_reference: Option<String>,
    pub note: String,
}

impl AssetCandidate {
    /// Build a candidate from direct JSON-RPC observations.
    /// These are provider-reported observations, not proofs of ownership or recoverability.
    pub fn from_rpc(
        chain_id: String,
        address: String,
        native_balance_wei: String,
        bytecode_bytes: usize,
        observed_at_block: String,
    ) -> Self {
        let is_contract = bytecode_bytes > 0;
        let has_balance = native_balance_wei != "0x0" && native_balance_wei != "0x00";
        let status = if has_balance {
            CandidateStatus::BalanceVerified
        } else {
            CandidateStatus::Discovered
        };

        Self {
            chain_id: chain_id.clone(),
            address: address.clone(),
            native_balance_wei: native_balance_wei.clone(),
            bytecode_bytes,
            is_contract,
            observed_at_block: observed_at_block.clone(),
            status,
            authority: Authority::Unknown,
            activity_assessment: "Not assessed: historical transaction indexing is not part of this RPC-only inspection.".into(),
            recovery_assessment: "Unknown. A balance and deployed bytecode do not establish a claim path or recovery authority.".into(),
            evidence: vec![
                Evidence {
                    kind: "eth_getBalance".into(),
                    source: "Configured JSON-RPC endpoint".into(),
                    observed_value: native_balance_wei,
                    block_reference: Some(observed_at_block.clone()),
                    note: "Provider-reported native balance; independently corroborate before relying on it.".into(),
                },
                Evidence {
                    kind: "eth_getCode".into(),
                    source: "Configured JSON-RPC endpoint".into(),
                    observed_value: format!("{bytecode_bytes} byte(s) of runtime code"),
                    block_reference: Some(observed_at_block),
                    note: "Code presence identifies a contract account, not an available withdrawal function.".into(),
                },
                Evidence {
                    kind: "eth_chainId".into(),
                    source: "Configured JSON-RPC endpoint".into(),
                    observed_value: chain_id,
                    block_reference: None,
                    note: "Network identity reported by the configured endpoint.".into(),
                },
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_balance_does_not_imply_recoverability() {
        let candidate = AssetCandidate::from_rpc(
            "0x1".into(),
            "0x0000000000000000000000000000000000000001".into(),
            "0xde0b6b3a7640000".into(),
            42,
            "0x10".into(),
        );
        assert!(candidate.is_contract);
        assert_eq!(candidate.status, CandidateStatus::BalanceVerified);
        assert_eq!(candidate.authority, Authority::Unknown);
        assert!(candidate.recovery_assessment.starts_with("Unknown"));
    }

    #[test]
    fn empty_account_is_only_discovered() {
        let candidate = AssetCandidate::from_rpc(
            "0x1".into(),
            "0x0000000000000000000000000000000000000001".into(),
            "0x0".into(),
            0,
            "0x10".into(),
        );
        assert_eq!(candidate.status, CandidateStatus::Discovered);
        assert!(!candidate.is_contract);
    }
}
