//! Pure cost calculation from token usage and per-model pricing (section 6.4).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::Usage;

/// Per-model token prices in USD per 1,000,000 tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Price {
    /// USD per 1M uncached input tokens.
    pub input: f64,
    /// USD per 1M cached input tokens.
    pub cached_input: f64,
    /// USD per 1M output tokens.
    pub output: f64,
}

/// Mapping from model name to its [`Price`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PriceTable {
    prices: BTreeMap<String, Price>,
}

impl PriceTable {
    /// Creates an empty price table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a price table populated with the default model pricing from section 6.7.
    #[must_use]
    pub fn with_defaults() -> Self {
        let mut table = Self::new();
        table.insert(
            "gpt-5.4-mini",
            Price {
                input: 0.75,
                cached_input: 0.075,
                output: 4.5,
            },
        );
        table
    }

    /// Creates a price table from an existing map.
    #[must_use]
    pub fn from_map(prices: BTreeMap<String, Price>) -> Self {
        Self { prices }
    }

    /// Inserts or replaces the price entry for `model`.
    pub fn insert(&mut self, model: impl Into<String>, price: Price) {
        self.prices.insert(model.into(), price);
    }

    /// Looks up the configured price for `model`.
    #[must_use]
    pub fn get(&self, model: &str) -> Option<&Price> {
        self.prices.get(model)
    }

    /// Returns a read-only view of all configured model prices.
    #[must_use]
    pub fn prices(&self) -> &BTreeMap<String, Price> {
        &self.prices
    }

    /// Computes USD cost for `usage`, or returns `None` when the model has no price configured.
    #[must_use]
    pub fn cost_usd(&self, usage: &Usage) -> Option<f64> {
        let price = self.prices.get(&usage.model)?;
        let cached = usage.cached_input_tokens.min(usage.input_tokens);
        let uncached = usage.input_tokens.saturating_sub(cached);
        let cost = ((uncached as f64) * price.input
            + (cached as f64) * price.cached_input
            + (usage.output_tokens as f64) * price.output)
            / 1_000_000.0;
        Some(cost)
    }
}

/// Thread-safe, hot-swappable [`PriceTable`] shared between settings/backfill writers
/// and the pipeline's cost meter (`price-plan` P-8).
#[derive(Debug, Clone)]
pub struct SharedPriceTable {
    inner: Arc<RwLock<PriceTable>>,
}

impl SharedPriceTable {
    /// Creates a new shared price table initialized with `prices`.
    #[must_use]
    pub fn new(prices: PriceTable) -> Self {
        Self {
            inner: Arc::new(RwLock::new(prices)),
        }
    }

    /// Returns a cloned snapshot of the current [`PriceTable`].
    #[must_use]
    pub fn snapshot(&self) -> PriceTable {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Replaces the entire active [`PriceTable`].
    pub fn replace(&self, prices: PriceTable) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = prices;
    }

    /// Inserts or updates the price entry for `model`.
    pub fn insert(&self, model: impl Into<String>, price: Price) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(model, price);
    }

    /// Looks up the current configured price for `model`.
    #[must_use]
    pub fn get(&self, model: &str) -> Option<Price> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(model)
            .copied()
    }

    /// Computes USD cost for `usage` against the current price table.
    #[must_use]
    pub fn cost_usd(&self, usage: &Usage) -> Option<f64> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cost_usd(usage)
    }
}

impl Default for SharedPriceTable {
    fn default() -> Self {
        Self::new(PriceTable::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(actual: f64, expected: f64) {
        let diff = (actual - expected).abs();
        assert!(
            diff < 1e-12,
            "expected {expected}, got {actual} (diff={diff})"
        );
    }

    #[test]
    fn cost_vectors_from_section_6_4() {
        let table = PriceTable::with_defaults();

        // Vector 1: 38 input, 0 cached, 10 output -> 0.0000735
        let v1 = table.cost_usd(&Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 38,
            cached_input_tokens: 0,
            output_tokens: 10,
        });
        approx_eq(v1.expect("priced model"), 0.0000735);

        // Vector 2: 314 input, 0 cached, 124 output -> 0.0007935
        let v2 = table.cost_usd(&Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 314,
            cached_input_tokens: 0,
            output_tokens: 124,
        });
        approx_eq(v2.expect("priced model"), 0.0007935);

        // Vector 3: 1,000,000 input, 1,000,000 cached, 0 output -> 0.075
        let v3 = table.cost_usd(&Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 1_000_000,
            cached_input_tokens: 1_000_000,
            output_tokens: 0,
        });
        approx_eq(v3.expect("priced model"), 0.075);

        // Vector 4: unpriced model -> None
        let v4 = table.cost_usd(&Usage {
            model: "unpriced-model".to_string(),
            input_tokens: 100,
            cached_input_tokens: 0,
            output_tokens: 50,
        });
        assert_eq!(v4, None);
    }
}
