//! What a venue says about coins apart from the markets it lists: which are the biggest, and what
//! they look like.

use crate::model::market::coin::Coin;
use crate::service::market::error::ProviderError;

/// A venue that ranks the coins it lists by market cap.
pub trait CoinDirectory: Send + Sync {
    /// The `limit` coins with the biggest market caps, biggest first. Blocks: not for the frame
    /// loop.
    fn top_coins(&self, limit: usize) -> Result<Vec<Coin>, ProviderError>;

    /// The artwork of the coin the venue knows as `id`; `None` for one it does not list.
    fn artwork_of(&self, id: &str) -> Result<Option<String>, ProviderError>;

    /// The artwork of the coin traded as `symbol`: of those listed under that ticker, the biggest;
    /// with none, the biggest coin of any ticker the venue found. `None` when it found no coin.
    fn artwork_for_symbol(&self, symbol: &str) -> Result<Option<String>, ProviderError>;
}
