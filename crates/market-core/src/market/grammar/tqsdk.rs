//! TqSdk writes `EXCHANGE.product` (`SHFE.rb2610`), main continuous `KQ.m@SHFE.rb` and index
//! `KQ.i@SHFE.rb`. Display names append ` — ` and a Chinese description.

use super::SymbolGrammar;
use super::head_of;

fn product_id(upper_head: &str) -> &str {
    let rest = upper_head
        .strip_prefix("KQ.M@")
        .or_else(|| upper_head.strip_prefix("KQ.I@"))
        .unwrap_or(upper_head);
    let after_dot = rest.split_once('.').map_or(rest, |(_, code)| code);
    let product = after_dot.trim_end_matches(|c: char| c.is_ascii_digit());
    if product.is_empty() {
        upper_head
    } else {
        product
    }
}

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_owned()
    }

    fn display(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.trim().to_uppercase();
        let head = head_of(&upper);
        product_id(head).to_owned()
    }
}