//! Pieces of a URL built from text a person typed.

/// `text` as one value of a query string or one path segment: every byte but the unreserved
/// ones (letters, digits and `-_.~`) becomes `%XX`, so a space, an `&`, a `#` or a character
/// outside ASCII (a Chinese name searched for) reaches the server as what was typed.
pub fn encode_component(text: &str) -> String {
    encode_keeping(text, b"")
}

/// Symbols as one value or path segment that lists them: each encoded, commas between.
pub(crate) fn encode_list<'a>(symbols: impl IntoIterator<Item = &'a str>) -> String {
    let encoded: Vec<String> = symbols.into_iter().map(encode_component).collect();
    encoded.join(",")
}

/// A pair written with a slash (`BTC/USD`) as the value of a query, which takes a slash as it is.
pub(crate) fn encode_pair(pair: &str) -> String {
    encode_keeping(pair, b"/")
}

/// A DEX pool's id, which may be made of its coins' types (`0x2::sui::SUI`): a path and a query
/// both take a colon as it is.
pub(crate) fn encode_pool(id: &str) -> String {
    encode_keeping(id, b":")
}

fn encode_keeping(text: &str, kept: &[u8]) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || kept.contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One value of a query string as text again: `+` is a space and `%XX` its byte. A `%` that
/// starts no byte stays as written, and bytes that are not UTF-8 are replaced.
pub fn decode_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(if bytes[at] == b'+' { b' ' } else { bytes[at] });
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreserved_characters_stay_and_everything_else_is_escaped() {
        assert_eq!(encode_component("btc-usd_1.5~x"), "btc-usd_1.5~x");
        assert_eq!(encode_component("a b&c=d#e%f"), "a%20b%26c%3Dd%23e%25f");
    }

    #[test]
    fn a_query_value_reads_back_as_the_text_it_was() {
        let text = "a b&c=d#e%f 比特币";
        assert_eq!(decode_component(&encode_component(text)), text);
        assert_eq!(decode_component("a+b%3a%2B"), "a b:+");
        assert_eq!(decode_component("50%, %zz, %+f, %4"), "50%, %zz, % f, %4");
    }

    #[test]
    fn text_outside_ascii_is_escaped_byte_by_byte() {
        assert_eq!(encode_component("比特币"), "%E6%AF%94%E7%89%B9%E5%B8%81");
        assert_eq!(encode_component("café"), "caf%C3%A9");
        assert_eq!(encode_component(""), "");
    }

    #[test]
    fn a_market_of_each_kind_keeps_its_address() {
        assert_eq!(
            encode_list(["BTC-USD", "BRK.B", "EUR_USD"]),
            "BTC-USD,BRK.B,EUR_USD"
        );
        assert_eq!(encode_pair("BTC/USD"), "BTC/USD");
        assert_eq!(encode_pool("0x2::sui::SUI"), "0x2::sui::SUI");
        assert_eq!(encode_list(["A,B", "C&d=1"]), "A%2CB,C%26d%3D1");
        assert_eq!(encode_pair("BTC/USD?x"), "BTC/USD%3Fx");
        assert_eq!(encode_pool("solana/../x"), "solana%2F..%2Fx");
    }
}
