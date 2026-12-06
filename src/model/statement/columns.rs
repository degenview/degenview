//! Per-section choices for the raw statement table: which columns it shows, in what order, and
//! what each is called. Local to this Mac, like the statement itself.
//!
//! A choice is keyed by the column's letters and digits, so a spelling change in the query keeps
//! the user's choice. A column the query stops carrying stays in the list by its last name, is
//! named under the table, and comes back if the query carries it again.

use degenview_broker_core::Section;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn yes() -> bool {
    true
}

/// The chosen columns of every section the user has edited.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct DataColumns {
    #[serde(default)]
    pub sections: BTreeMap<String, SectionColumns>,
}

impl DataColumns {
    /// The choices for the section `name`, under the key a choice is stored with.
    pub fn section(&self, name: &str) -> Option<&SectionColumns> {
        self.sections.get(&section_key(name))
    }

    /// Stores `choices` for `name`, replacing what was there.
    pub fn set_section(&mut self, name: &str, choices: SectionColumns) {
        self.sections.insert(section_key(name), choices);
    }
}

/// One section's chosen columns, in the order the table reads them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SectionColumns {
    #[serde(default)]
    pub columns: Vec<ColumnChoice>,
}

impl SectionColumns {
    /// Every column the section carries, in the delivery's order, shown and with its own name.
    pub fn defaults(section: &Section) -> Self {
        Self {
            columns: section
                .columns
                .iter()
                .map(|name| ColumnChoice::new(name))
                .collect(),
        }
    }

    /// The saved choices with a column the query has gained since appended, shown. A column the
    /// user hid stays hidden; a column the query dropped stays in the list for the next read.
    pub fn merged(&self, section: &Section) -> Self {
        let mut merged = self.clone();
        for name in &section.columns {
            let key = column_key(name);
            if !merged.columns.iter().any(|choice| choice.key == key) {
                merged.columns.push(ColumnChoice::new(name));
            }
        }
        merged
    }

    /// The columns the table draws, in order, with a missing column named rather than left blank.
    pub fn effective(&self, section: &Section) -> EffectiveColumns {
        let choices = self.merged(section);
        let mut used = vec![false; section.columns.len()];
        let mut columns = Vec::new();
        let mut missing = Vec::new();
        for choice in &choices.columns {
            let Some(index) = section
                .columns
                .iter()
                .position(|name| column_key(name) == choice.key)
            else {
                missing.push(choice.title().to_owned());
                continue;
            };
            used[index] = true;
            if !choice.shown {
                continue;
            }
            // A renamed column reads its new name; an untouched one follows the query's current
            // spelling, so a rename of a field in the query is seen without the user acting.
            let title = choice
                .title
                .clone()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| section.columns[index].clone());
            columns.push(EffectiveColumn {
                source: index,
                title,
            });
        }
        // A table that somehow reached no choice still shows every column rather than nothing.
        for (index, name) in section.columns.iter().enumerate() {
            if !used[index] {
                columns.push(EffectiveColumn {
                    source: index,
                    title: name.clone(),
                });
            }
        }
        EffectiveColumns { columns, missing }
    }
}

/// One column a table draws: where its cells are read from, and what its header says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EffectiveColumn {
    pub source: usize,
    pub title: String,
}

/// The table's columns and the chosen columns the statement no longer carries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EffectiveColumns {
    pub columns: Vec<EffectiveColumn>,
    pub missing: Vec<String>,
}

/// One column the user has chosen: the key that survives a spelling change, the name it last had,
/// an optional rename, and whether the table shows it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ColumnChoice {
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "yes")]
    pub shown: bool,
}

impl ColumnChoice {
    fn new(name: &str) -> Self {
        Self {
            key: column_key(name),
            name: name.to_owned(),
            title: None,
            shown: true,
        }
    }

    /// What the column is called where the query no longer carries it.
    pub fn title(&self) -> &str {
        self.title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(&self.name)
    }
}

/// A name reduced to its letters and digits, so `Cost Basis Price`, `costBasisPrice` and
/// `COST_BASIS_PRICE` are one column.
pub fn column_key(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

fn section_key(name: &str) -> String {
    column_key(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::Cell;

    fn section() -> Section {
        Section {
            name: "Transaction Fees".to_owned(),
            columns: vec![
                "Symbol".to_owned(),
                "TaxDescription".to_owned(),
                "TaxAmount".to_owned(),
            ],
            rows: vec![vec![
                Cell::Text("AAPL".to_owned()),
                Cell::Text("Sales Tax".to_owned()),
                Cell::Text("1.25".to_owned()),
            ]],
        }
    }

    fn choices(columns: &[(&str, bool)]) -> SectionColumns {
        SectionColumns {
            columns: columns
                .iter()
                .map(|(name, shown)| ColumnChoice {
                    key: column_key(name),
                    name: (*name).to_owned(),
                    title: None,
                    shown: *shown,
                })
                .collect(),
        }
    }

    #[test]
    fn the_defaults_show_every_column_in_the_deliverys_order() {
        let section = section();
        let effective = SectionColumns::defaults(&section).effective(&section);
        assert_eq!(
            effective.columns,
            vec![
                EffectiveColumn {
                    source: 0,
                    title: "Symbol".to_owned()
                },
                EffectiveColumn {
                    source: 1,
                    title: "TaxDescription".to_owned()
                },
                EffectiveColumn {
                    source: 2,
                    title: "TaxAmount".to_owned()
                },
            ]
        );
        assert!(effective.missing.is_empty());
    }

    #[test]
    fn hiding_reordering_and_renaming_are_honoured() {
        let section = section();
        let mut choices = choices(&[("TaxAmount", true), ("Symbol", false)]);
        choices.columns[0].title = Some("Fee".to_owned());
        let effective = choices.effective(&section);
        assert_eq!(
            effective.columns,
            vec![
                EffectiveColumn {
                    source: 2,
                    title: "Fee".to_owned()
                },
                // A column the user did not name follows the query's spelling.
                EffectiveColumn {
                    source: 1,
                    title: "TaxDescription".to_owned()
                },
            ]
        );
        assert!(effective.missing.is_empty());
    }

    #[test]
    fn a_dropped_column_is_named_and_a_new_one_is_appended_shown() {
        let section = Section {
            columns: vec!["Symbol".to_owned(), "BrokerFee".to_owned()],
            ..section()
        };
        let mut choices = choices(&[("Symbol", true), ("TaxAmount", true)]);
        choices.columns[1].title = Some("Old fee".to_owned());
        let effective = choices.effective(&section);
        assert_eq!(
            effective.columns,
            vec![
                EffectiveColumn {
                    source: 0,
                    title: "Symbol".to_owned()
                },
                EffectiveColumn {
                    source: 1,
                    title: "BrokerFee".to_owned()
                },
            ]
        );
        assert_eq!(effective.missing, vec!["Old fee".to_owned()]);
    }

    #[test]
    fn a_column_name_keeps_its_choice_through_case_and_punctuation() {
        assert_eq!(column_key("Cost Basis Price"), column_key("costBasisPrice"));
        assert_eq!(column_key("COST_BASIS_PRICE"), column_key("CostBasisPrice"));
        assert_ne!(column_key("TaxAmount"), column_key("Taxes"));
    }

    #[test]
    fn a_section_is_stored_under_the_key_a_choice_uses() {
        let mut data = DataColumns::default();
        data.set_section(
            "Transaction Fees",
            choices(&[("Symbol", false), ("TaxAmount", true)]),
        );
        assert!(data.section("transaction fees").is_some());
        assert!(data.section("TRANSACTION_FEES").is_some());
        assert!(data.section("Trades").is_none());
    }

    #[test]
    fn a_rename_to_nothing_falls_back_to_the_last_name() {
        let mut choice = ColumnChoice::new("TaxAmount");
        choice.title = Some("  ".to_owned());
        assert_eq!(choice.title(), "TaxAmount");
        choice.title = Some("Fee".to_owned());
        assert_eq!(choice.title(), "Fee");
    }
}
