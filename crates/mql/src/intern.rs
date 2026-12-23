//! Interned names. Every identifier, keyword spelling and literal text in a token or AST is a
//! [`Symbol`]; comparisons are integer equality and nothing is allocated per occurrence.

use std::collections::HashMap;

/// An interned string index. Valid only within the [`Interner`] that created it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Symbol(pub u32);

impl Symbol {
    pub const EMPTY: Symbol = Symbol(0);
}

#[derive(Clone, Debug, Default)]
pub struct Interner {
    strings: Vec<String>,
    map: HashMap<String, Symbol>,
}

impl Interner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, text: &str) -> Symbol {
        if let Some(existing) = self.map.get(text) {
            return *existing;
        }
        let symbol = Symbol(u32::try_from(self.strings.len()).unwrap_or(u32::MAX));
        let owned = text.to_owned();
        self.strings.push(owned.clone());
        self.map.insert(owned, symbol);
        symbol
    }

    /// Never fails: an unknown symbol resolves to `""`.
    pub fn resolve(&self, symbol: Symbol) -> &str {
        self.strings
            .get(symbol.0 as usize)
            .map_or("", String::as_str)
    }

    pub fn len(&self) -> usize {
        self.strings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}
