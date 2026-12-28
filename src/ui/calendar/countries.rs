//! The economies' names. The provider names many of them only by code.

use crate::i18n::tr_c;
use degenview_calendar::Country;
use icu_normalizer::DecomposingNormalizerBorrowed;

/// What `name` is listed by: its letters without their accents, so Ägypten stands with the A's.
pub fn sort_key(name: &str) -> String {
    DecomposingNormalizerBorrowed::new_nfd()
        .normalize(name)
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        // Letters of their own to Unicode, which readers look for beside the plain one.
        .map(|c| match c {
            'ł' => 'l',
            'ø' => 'o',
            'đ' => 'd',
            other => other,
        })
        .collect()
}

/// The name of the country with the two-letter `code` in the app's language; `None` for a code
/// not known here.
pub fn name_of(code: &str) -> Option<&'static str> {
    Some(match code {
        "ae" => tr_c!("country", "United Arab Emirates"),
        "at" => tr_c!("country", "Austria"),
        "au" => tr_c!("country", "Australia"),
        "be" => tr_c!("country", "Belgium"),
        "bg" => tr_c!("country", "Bulgaria"),
        "br" => tr_c!("country", "Brazil"),
        "ca" => tr_c!("country", "Canada"),
        "ch" => tr_c!("country", "Switzerland"),
        "cn" => tr_c!("country", "China"),
        "co" => tr_c!("country", "Colombia"),
        "cz" => tr_c!("country", "Czech Republic"),
        "de" => tr_c!("country", "Germany"),
        "dk" => tr_c!("country", "Denmark"),
        "ee" => tr_c!("country", "Estonia"),
        "eg" => tr_c!("country", "Egypt"),
        "es" => tr_c!("country", "Spain"),
        "eu" => tr_c!("country", "European Union"),
        "fi" => tr_c!("country", "Finland"),
        "fr" => tr_c!("country", "France"),
        "gb" => tr_c!("country", "United Kingdom"),
        "ge" => tr_c!("country", "Georgia"),
        "gr" => tr_c!("country", "Greece"),
        "hk" => tr_c!("country", "Hong Kong"),
        "hr" => tr_c!("country", "Croatia"),
        "hu" => tr_c!("country", "Hungary"),
        "id" => tr_c!("country", "Indonesia"),
        "ie" => tr_c!("country", "Ireland"),
        "il" => tr_c!("country", "Israel"),
        "in" => tr_c!("country", "India"),
        "it" => tr_c!("country", "Italy"),
        "jp" => tr_c!("country", "Japan"),
        "kr" => tr_c!("country", "South Korea"),
        "kz" => tr_c!("country", "Kazakhstan"),
        "lt" => tr_c!("country", "Lithuania"),
        "lv" => tr_c!("country", "Latvia"),
        "mx" => tr_c!("country", "Mexico"),
        "my" => tr_c!("country", "Malaysia"),
        "nl" => tr_c!("country", "Netherlands"),
        "no" => tr_c!("country", "Norway"),
        "nz" => tr_c!("country", "New Zealand"),
        "ph" => tr_c!("country", "Philippines"),
        "pl" => tr_c!("country", "Poland"),
        "pt" => tr_c!("country", "Portugal"),
        "ro" => tr_c!("country", "Romania"),
        "ru" => tr_c!("country", "Russia"),
        "sa" => tr_c!("country", "Saudi Arabia"),
        "se" => tr_c!("country", "Sweden"),
        "sg" => tr_c!("country", "Singapore"),
        "si" => tr_c!("country", "Slovenia"),
        "sk" => tr_c!("country", "Slovakia"),
        "th" => tr_c!("country", "Thailand"),
        "tr" => tr_c!("country", "Turkey"),
        "tw" => tr_c!("country", "Taiwan"),
        "ua" => tr_c!("country", "Ukraine"),
        "us" => tr_c!("country", "United States"),
        "vn" => tr_c!("country", "Vietnam"),
        "ww" => tr_c!("country", "World"),
        "za" => tr_c!("country", "South Africa"),
        _ => return None,
    })
}

/// The name of `country` in the app's language; the provider's for a code not known here.
pub fn name(country: &Country) -> &str {
    name_of(&country.code).unwrap_or(&country.name)
}

#[cfg(test)]
mod tests {
    use super::{name_of, sort_key};

    #[test]
    fn every_stock_market_country_has_a_name() {
        for code in degenview_market_core::market::country::stock_countries() {
            assert!(name_of(code).is_some(), "{code}");
        }
        assert_eq!(name_of("eg"), Some("Egypt"));
        assert_eq!(name_of("co"), Some("Colombia"));
        assert_eq!(name_of("zz"), None);
    }

    #[test]
    fn accented_names_are_listed_with_their_plain_letters() {
        let mut names = ["Zypern", "Österreich", "Ägypten", "Łotwa", "Norwegen"];
        names.sort_by_cached_key(|name| sort_key(name));
        assert_eq!(
            names,
            ["Ägypten", "Łotwa", "Norwegen", "Österreich", "Zypern"]
        );
    }
}
