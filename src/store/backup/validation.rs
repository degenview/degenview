use super::*;
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::annotation::asset::verified_bytes;
use crate::model::pine::instance::PineInstance;
use crate::model::portfolio::{Portfolio, card::PortfolioCard};
use crate::model::watchlist::{WatchlistEntry, WatchlistInstrument};
use crate::model::{Drawing, Geometry, PersistedChart};
use crate::store::Document;
use degenview_chart_core::grid::ChartColumn;
use degenview_market_core::InstrumentId;
use std::collections::{BTreeSet, HashSet};

const MAX_CHARTS: usize = 64;
pub(super) const MAX_DOCUMENTS: usize = 8192;
const MAX_ASSET_BYTES: usize = 44 * 1024 * 1024;
/// A bound on a stored name, far above what any name field of the app takes. The backup does not
/// judge names: whatever the app keeps must stay exportable.
const MAX_NAME: usize = 4096;

impl Payload {
    pub(super) fn charts(&self) -> impl Iterator<Item = &PersistedChart> {
        self.tabs
            .iter()
            .filter_map(PersistedTab::workspace)
            .flat_map(|workspace| &workspace.charts)
            .chain(self.layouts.iter().flat_map(|layout| &layout.charts))
    }

    fn pine_instances(&self) -> impl Iterator<Item = &PineInstance> {
        self.charts().flat_map(|chart| &chart.pine_instances).chain(
            self.tabs
                .iter()
                .filter_map(PersistedTab::workspace)
                .filter_map(|workspace| workspace.unsaved.as_ref()?.layout.as_ref())
                .flat_map(|layout| &layout.configs)
                .filter_map(|config| config.studies.as_ref())
                .flat_map(|studies| &studies.scripts),
        )
    }

    fn drawings(&self) -> impl Iterator<Item = &Drawing> {
        self.charts()
            .flat_map(|chart| chart.drawings.all())
            .chain(self.shared_drawings.iter().map(|shared| &shared.drawing))
            .chain(
                self.tabs
                    .iter()
                    .filter_map(PersistedTab::workspace)
                    .flat_map(|workspace| &workspace.shared)
                    .map(|shared| &shared.drawing),
            )
            .chain(
                self.tabs
                    .iter()
                    .filter_map(PersistedTab::workspace)
                    .filter_map(|workspace| workspace.unsaved.as_ref()?.drawings.as_ref())
                    .flat_map(|drawings| drawings.values().flat_map(|drawings| drawings.all())),
            )
    }

    pub(super) fn asset_references(&self) -> BTreeSet<String> {
        self.drawings()
            .filter_map(|drawing| match drawing.geometry()? {
                Geometry::Image(image) => Some(image.asset.clone()),
                Geometry::Card { card, .. } => card.meta.as_ref()?.avatar.clone(),
                _ => None,
            })
            .collect()
    }

    fn cards(&self) -> impl Iterator<Item = PortfolioCard> {
        self.charts()
            .filter_map(|chart| chart.card)
            .chain(
                self.watchlists
                    .iter()
                    .flat_map(|list| list.instruments())
                    .filter_map(|row| row.card),
            )
            .chain(
                self.tabs
                    .iter()
                    .filter_map(PersistedTab::workspace)
                    .filter_map(|workspace| workspace.unsaved.as_ref()?.layout.as_ref())
                    .flat_map(|layout| &layout.configs)
                    .filter_map(|chart| chart.card),
            )
    }

    /// The portfolios cards point at by id. A card for all portfolios shows the destination's
    /// own, whatever they are.
    pub(super) fn portfolio_ids(&self) -> BTreeSet<u64> {
        self.cards().filter_map(|card| card.portfolio_id).collect()
    }

    /// Portfolios stay on their computer and are numbered per installation, so a card's id means
    /// something here only when the portfolio behind it is the same one. Every other card is
    /// turned into an All Portfolios card. Returns how many were.
    pub(super) fn retarget_cards(&mut self, here: &BTreeMap<u64, String>) -> usize {
        let witnesses = std::mem::take(&mut self.portfolio_dependencies);
        let mut moved = 0;
        let mut retarget = |card: &mut Option<PortfolioCard>| {
            if let Some(card) = card
                && let Some(id) = card.portfolio_id
                && !witnesses
                    .get(&id)
                    .is_some_and(|hash| here.get(&id) == Some(hash))
            {
                card.portfolio_id = None;
                moved += 1;
                return true;
            }
            false
        };
        for layout in &mut self.layouts {
            for chart in &mut layout.charts {
                retarget(&mut chart.card);
            }
        }
        for tab in &mut self.tabs {
            let PersistedTab::Chart(workspace) = tab else {
                continue;
            };
            for chart in &mut workspace.charts {
                retarget(&mut chart.card);
            }
            if let Some(layout) = workspace
                .unsaved
                .as_mut()
                .and_then(|unsaved| unsaved.layout.as_mut())
            {
                for config in &mut layout.configs {
                    retarget(&mut config.card);
                }
            }
        }
        for list in &mut self.watchlists {
            let mut seen = HashSet::new();
            list.entries.retain_mut(|entry| {
                let WatchlistEntry::Instrument(row) = entry else {
                    return true;
                };
                if retarget(&mut row.card)
                    && let Some(card) = row.card
                {
                    let id = row.id;
                    *row = WatchlistInstrument::for_card(card, "All Portfolios");
                    row.id = id;
                }
                // Two cards of one kind become the same row once both cover all portfolios.
                row.card.is_none() || seen.insert(row.instrument.key())
            });
        }
        self.portfolio_dependencies = witnesses
            .into_iter()
            .filter(|(id, hash)| here.get(id) == Some(hash))
            .collect();
        moved
    }

    pub(super) fn sources(&self) -> Vec<DataSource> {
        let mut sources = HashSet::new();
        for chart in self.charts().filter(|chart| chart.card.is_none()) {
            sources.insert(chart.source);
            sources.extend(
                chart
                    .overlays
                    .iter()
                    .map(|overlay| overlay.instrument.source),
            );
        }
        sources.extend(
            self.watchlists
                .iter()
                .flat_map(|list| list.instruments())
                .filter(|item| item.card.is_none())
                .map(|item| item.instrument.source),
        );
        let mut sources: Vec<_> = sources.into_iter().collect();
        sources.sort_by_key(|source| source.watchlist_slug());
        sources
    }

    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.version != 1 {
            return Err(Error::Version);
        }
        check_name(&self.app_version)?;
        documents(&self.watchlists)?;
        documents(&self.layouts)?;
        documents(&self.tabs)?;
        documents(&self.chart_templates)?;
        documents(&self.drawing_templates)?;
        documents(&self.editor_themes)?;
        documents(&self.app_themes)?;
        documents(&self.shared_drawings)?;
        documents(&self.assets)?;
        self.preferences.validate()?;
        crate::store::scripts::backup::validate(&self.scripts)?;

        let mut favorites = false;
        for list in &self.watchlists {
            if list.is_favorites && std::mem::replace(&mut favorites, true) {
                return Err(Error::Content);
            }
            check_name(&list.name)?;
            unique(list.entries.iter().map(|entry| entry.id()))?;
        }
        for layout in &self.layouts {
            check_name(&layout.name)?;
            check_charts(&layout.charts, layout.columns.as_deref())?;
        }
        for tab in &self.tabs {
            if tab.id() == 0 || tab.id() == u64::MAX || matches!(tab, PersistedTab::Unknown(_)) {
                return Err(Error::Content);
            }
            if let Some(workspace) = tab.workspace() {
                check_charts(&workspace.charts, Some(&workspace.columns))?;
                if workspace.next_id == u64::MAX {
                    return Err(Error::Content);
                }
                check_shared(&workspace.shared)?;
            }
        }
        unique(self.tabs.iter().filter_map(|tab| match tab {
            PersistedTab::Special(tab) => Some(tab.kind as u8),
            _ => None,
        }))?;
        if self
            .selected_tab
            .is_some_and(|id| !self.tabs.iter().any(|tab| tab.id() == id))
        {
            return Err(Error::Content);
        }
        // References the app itself lets dangle (a deleted script or layout, a template or theme
        // that is gone) are not checked: each has a fallback where it is read.
        check_shared(&self.shared_drawings)?;
        for instance in self.pine_instances() {
            if instance.source.len() > 2 * 1024 * 1024 || instance.id == u64::MAX {
                return Err(Error::TooLarge);
            }
        }
        let cards = self.portfolio_ids();
        if self.portfolio_dependencies.iter().any(|(id, hash)| {
            !cards.contains(id) || !crate::model::annotation::image_content::is_asset_id(hash)
        }) {
            return Err(Error::Content);
        }

        let mut total_bytes = 0;
        for asset in &self.assets {
            let bytes = verified_bytes(asset).ok_or(Error::Content)?;
            total_bytes += bytes.len();
            if total_bytes > MAX_ASSET_BYTES {
                return Err(Error::TooLarge);
            }
        }
        // A picture a drawing names may not be on this computer yet; one nothing names is not
        // part of the backup.
        let references = self.asset_references();
        if self
            .assets
            .iter()
            .any(|asset| !references.contains(&asset.id))
        {
            return Err(Error::Content);
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    if name.len() > MAX_NAME {
        return Err(Error::Content);
    }
    Ok(())
}

fn unique<T: Eq + std::hash::Hash>(values: impl Iterator<Item = T>) -> Result<(), Error> {
    let mut ids = HashSet::new();
    for value in values {
        if !ids.insert(value) {
            return Err(Error::Content);
        }
    }
    Ok(())
}

fn documents<T: Document>(documents: &[T]) -> Result<(), Error> {
    if documents.len() > MAX_DOCUMENTS {
        return Err(Error::TooLarge);
    }
    unique(documents.iter().map(Document::document_id))
}

fn check_shared(drawings: &[SyncedDrawing]) -> Result<(), Error> {
    unique(drawings.iter().map(|drawing| drawing.id))?;
    if drawings.iter().any(|drawing| !drawing.is_sound()) {
        return Err(Error::Content);
    }
    Ok(())
}

fn check_charts(charts: &[PersistedChart], columns: Option<&[ChartColumn]>) -> Result<(), Error> {
    if charts.len() > MAX_CHARTS {
        return Err(Error::TooLarge);
    }
    unique(charts.iter().map(|chart| chart.id))?;
    for chart in charts {
        if chart.id == u64::MAX || chart.symbol.len() > MAX_NAME {
            return Err(Error::Content);
        }
        unique(chart.pine_instances.iter().map(|instance| instance.id))?;
        unique(chart.overlays.iter().map(|overlay| overlay.id))?;
    }
    if let Some(columns) = columns {
        unique(columns.iter().map(|column| column.id))?;
        let ids = columns
            .iter()
            .flat_map(|column| column.chart_ids().iter().copied());
        unique(ids.clone())?;
        let held: HashSet<_> = charts.iter().map(|chart| chart.id).collect();
        if ids.into_iter().any(|id| !held.contains(&id))
            || columns.iter().any(|column| column.id == u64::MAX)
        {
            return Err(Error::Content);
        }
    }
    Ok(())
}

/// Only identity witnesses travel. Excluded records, transactions and user data stay in the
/// profile.
pub(super) fn portfolios(
    store: &Store,
    ids: BTreeSet<u64>,
) -> Result<BTreeMap<u64, String>, Error> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let portfolios: Vec<Portfolio> = store.documents_strict("portfolio")?;
    portfolios
        .iter()
        .filter(|portfolio| ids.contains(&portfolio.id))
        .map(|portfolio| {
            let identity = (
                portfolio.id,
                portfolio.created_at,
                portfolio.base_currency,
                &portfolio.name,
            );
            let bytes = serde_json::to_vec(&identity).map_err(|_| Error::Content)?;
            Ok((portfolio.id, crate::model::encoding::sha256_hex(&bytes)))
        })
        .collect()
}

pub(super) fn check_dependencies(
    store: &Store,
    local: &Payload,
    incoming: &Payload,
) -> Result<(), Error> {
    let alerts = store.documents_strict::<PineAlertSubscription>("pine_alert_subscription")?;
    for alert in alerts {
        let matching = |payload: &Payload| {
            let market = crate::model::chart::session_choice::split(&alert.symbol_key).0;
            let tab_open = payload.tabs.iter().any(|tab| {
                Some(tab.id()) == alert.workspace_id
                    && tab
                        .workspace()
                        .is_some_and(|workspace| !workspace.charts.is_empty())
            });
            let mut targets: Vec<_> = payload
                .tabs
                .iter()
                .filter_map(PersistedTab::workspace)
                .filter(|workspace| !tab_open || Some(workspace.id) == alert.workspace_id)
                .flat_map(|workspace| workspace.charts.iter().map(move |chart| (workspace, chart)))
                .filter(|(_, chart)| chart.id == alert.chart_id)
                .filter(|(workspace, chart)| {
                    Some(workspace.id) == alert.workspace_id
                        || InstrumentId::new(chart.source, &chart.symbol).key() == market
                })
                .map(|(workspace, chart)| {
                    let timeframe = chart.timeframe.unwrap_or(workspace.timeframe);
                    let scripts: Vec<_> = chart
                        .pine_instances
                        .iter()
                        .filter(|instance| {
                            alert.instance_id == Some(instance.id)
                                || alert.script_id.is_some()
                                    && alert.script_id == instance.script_id
                                || crate::store::scripts::hash_source(&instance.source)
                                    == alert.source_hash
                        })
                        .map(|instance| {
                            (
                                instance.id,
                                instance.script_id.clone(),
                                instance.source.clone(),
                                instance.inputs.clone(),
                            )
                        })
                        .collect();
                    (
                        workspace.id,
                        workspace.active_view,
                        chart.source,
                        chart.symbol.clone(),
                        timeframe,
                        chart.session,
                        scripts,
                    )
                })
                .collect();
            targets.sort_by_key(|target| target.0);
            targets
        };
        let saved_script = |payload: &Payload| {
            payload
                .scripts
                .iter()
                .find(|script| Some(&script.id) == alert.script_id.as_ref())
                .map(|script| crate::store::scripts::hash_source(&script.source))
        };
        if matching(local) != matching(incoming) || saved_script(local) != saved_script(incoming) {
            return Err(Error::Alert(alert.id));
        }
    }
    Ok(())
}
