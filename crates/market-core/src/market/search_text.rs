//! How a search query and the names it is matched against are made comparable.

/// Letters and digits only, upper-cased, with Vietnamese and Turkish letters on their ASCII base:
/// `btc/usd`, `BTC-USD` and `BTC USD` are all `BTCUSD`, an unaccented `sua viet` finds `Sữa Việt`
/// and `turk hava yollari` finds `Türk Hava Yolları`.
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .map(base_letter)
        .collect()
}

/// A Vietnamese or Turkish letter (upper case) on its ASCII base; every other character as it is.
/// Turkish has a dotless `ı` that upper-cases to `I` already, and a dotted `İ` that does not.
fn base_letter(c: char) -> char {
    match c {
        'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ầ' | 'Ấ' | 'Ẩ'
        | 'Ẫ' | 'Ậ' => 'A',
        'È' | 'É' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
        'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
        'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ờ' | 'Ớ' | 'Ở'
        | 'Ỡ' | 'Ợ' => 'O',
        'Ù' | 'Ú' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
        'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
        'Ö' => 'O',
        'Ü' => 'U',
        'Đ' => 'D',
        'İ' => 'I',
        'Ş' => 'S',
        'Ğ' => 'G',
        'Ç' => 'C',
        other => other,
    }
}

/// Whether a search for `needle` (as [`normalize`] writes text) finds a catalog entry that has
/// these `tickers` and this `name`: the start of a ticker or of the name, or, from three
/// characters, the start of a later word of the name (taking the words after it too, so `market
/// cap` finds `Crypto Total Market Cap`). Never the inside of a word: `eth` is Ether's and not
/// Tether's, `one` is not the Dow Jones. The one rule of every fixed list of markets the app
/// searches itself.
pub fn finds_entry<'a>(
    tickers: impl IntoIterator<Item = &'a str>,
    name: &str,
    needle: &str,
) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    let from_a_word = |first: usize| normalize(&words[first..].join(" ")).starts_with(needle);
    tickers
        .into_iter()
        .any(|ticker| normalize(ticker).starts_with(needle))
        || from_a_word(0)
        || (needle.len() >= 3 && (1..words.len()).any(from_a_word))
}

#[cfg(test)]
mod tests {
    use super::{finds_entry, normalize};

    #[test]
    fn vietnamese_letters_are_matched_on_their_ascii_base() {
        assert_eq!(
            normalize("Công ty Cổ phần Sữa Việt Nam"),
            "CONGTYCOPHANSUAVIETNAM"
        );
        assert_eq!(normalize("sua viet"), "SUAVIET");
        assert_eq!(normalize("Đầu tư"), "DAUTU");
        assert_eq!(normalize("BTC-USD"), "BTCUSD");
    }

    #[test]
    fn turkish_letters_are_matched_on_their_ascii_base() {
        assert_eq!(
            normalize("Türk Hava Yolları"),
            normalize("turk hava yollari")
        );
        assert_eq!(normalize("İş Bankası"), "ISBANKASI");
        assert_eq!(normalize("Koç Holding"), "KOCHOLDING");
        assert_eq!(normalize("Şişecam"), "SISECAM");
        assert_eq!(normalize("Doğan"), "DOGAN");
    }

    #[test]
    fn a_catalog_entry_is_found_by_the_start_of_a_ticker_a_name_or_a_later_word_and_never_by_the_inside_of_one()
     {
        let found =
            |needle: &str| finds_entry(["^DJI", "DJIA"], "Dow Jones Industrial Average", needle);
        for hit in [
            "dji",
            "djia",
            "dow",
            "dowjones",
            "jones",
            "industrial",
            "industrialaverage",
            "ind",
        ] {
            assert!(found(&normalize(hit)), "{hit}");
        }
        for miss in ["one", "ones", "rage", "ial", "wjo", "jo", "ust"] {
            assert!(!found(&normalize(miss)), "{miss}");
        }
        // Two letters begin a ticker or the name, not a later word.
        assert!(
            finds_entry(["X"], "Crypto Total", "CR") && !finds_entry(["X"], "Crypto Total", "TO")
        );
    }

    #[test]
    fn every_spelling_of_a_market_is_one() {
        for spelling in ["btc/usd", "BTC-USD", "BTC USD", " btc_usd "] {
            assert_eq!(normalize(spelling), "BTCUSD", "{spelling}");
        }
        assert_eq!(normalize("-/ "), "");
    }
}
