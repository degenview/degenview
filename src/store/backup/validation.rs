use super::*;
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::annotation::asset::verified_bytes;
use crate::model::drawings::synced::Scope;
use crate::model::pine::{bundled, instance::PineInstance};
use crate::model::portfolio::{Portfolio, card::PortfolioCard};
use crate::model::{Drawing, Geometry, PersistedChart};
use crate::store::Document;
use degenview_chart_core::grid::ChartColumn;
use degenview_market_core::InstrumentId;
use std::collections::{BTreeSet, HashSet};

const MAX_CHARTS: usize = 64;
pub(super) const MAX_DOCUMENTS: usize = 8192;
const MAX_ASSET_BYTES: usize = 44 * 1024 * 1024;
const MAX_NAME: usize = 512;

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

    pub(super) fn portfolio_ids(&self) -> BTreeSet<u64> {
        self.cards()
            .map(|card| card.portfolio_id.unwrap_or(0))
            .collect()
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
            unique(list.instruments().map(|row| row.instrument.key()))?;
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
                if workspace.next_id == u64::MAX
                    || workspace
                        .focused
                        .is_some_and(|id| !workspace.charts.iter().any(|chart| chart.id == id))
                    || workspace
                        .active_view
                        .is_some_and(|id| !self.layouts.iter().any(|layout| layout.id == id))
                {
                    return Err(Error::Content);
                }
                check_shared(&workspace.shared, &self.layouts, true)?;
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
        check_shared(&self.shared_drawings, &self.layouts, false)?;
        let scripts: HashSet<_> = self
            .scripts
            .iter()
            .map(|script| script.id.as_str())
            .collect();
        for instance in self.pine_instances() {
            if let Some(id) = &instance.script_id
                && !scripts.contains(id.as_str())
                && !id
                    .strip_prefix(bundled::SCRIPT_ID_PREFIX)
                    .is_some_and(|id| bundled::find(id).is_some())
            {
                return Err(Error::Content);
            }
            if instance.source.len() > 2 * 1024 * 1024 || instance.id == u64::MAX {
                return Err(Error::TooLarge);
            }
        }
        if let Some(id) = self.preferences.default_template
            && crate::model::chart::template::built_in(id).is_none()
            && !self
                .chart_templates
                .iter()
                .any(|template| template.id == id)
        {
            return Err(Error::Content);
        }
        if let Some(editor) = &self.preferences.editor
            && let crate::model::editor_theme::prefs::ThemeSelection::Custom(id) = editor.selected
            && !self.editor_themes.iter().any(|theme| theme.id == id)
        {
            return Err(Error::Content);
        }
        if self
            .portfolio_ids()
            .into_iter()
            .ne(self.portfolio_dependencies.keys().copied())
            || self
                .portfolio_dependencies
                .values()
                .any(|hash| !crate::model::annotation::image_content::is_asset_id(hash))
        {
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
        if self.asset_references() != self.assets.iter().map(|asset| asset.id.clone()).collect() {
            return Err(Error::Content);
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    if name.trim().is_empty() || name.len() > MAX_NAME || name.chars().any(char::is_control) {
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

fn check_shared(
    drawings: &[SyncedDrawing],
    layouts: &[SavedView],
    unnamed: bool,
) -> Result<(), Error> {
    unique(drawings.iter().map(|drawing| drawing.id))?;
    for drawing in drawings {
        if !drawing.is_sound()
            || match drawing.scope {
                Scope::Layout(0) if unnamed => false,
                Scope::Layout(id) => !layouts.iter().any(|layout| layout.id == id),
                Scope::Global => unnamed,
            }
        {
            return Err(Error::Content);
        }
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
        unique(chart.drawings.all().map(Drawing::stored_id))?;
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
/// profile. Aggregate cards depend on the exact set of active portfolios.
pub(super) fn portfolios(
    store: &Store,
    ids: BTreeSet<u64>,
) -> Result<BTreeMap<u64, String>, Error> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let portfolios: Vec<Portfolio> = store.documents_strict("portfolio")?;
    let identity = |portfolio: &Portfolio| {
        (
            portfolio.id,
            portfolio.created_at,
            portfolio.base_currency,
            portfolio.name.clone(),
        )
    };
    ids.into_iter()
        .map(|id| {
            let mut identities = if id == 0 {
                portfolios
                    .iter()
                    .filter(|portfolio| !portfolio.is_archived)
                    .map(identity)
                    .collect::<Vec<_>>()
            } else {
                vec![identity(
                    portfolios
                        .iter()
                        .find(|portfolio| portfolio.id == id)
                        .ok_or(Error::Portfolio(id))?,
                )]
            };
            identities.sort_by_key(|identity| identity.0);
            let bytes = serde_json::to_vec(&identities).map_err(|_| Error::Content)?;
            Ok((id, crate::model::encoding::sha256_hex(&bytes)))
        })
        .collect()
}

pub(super) fn check_dependencies(
    store: &Store,
    local: &Payload,
    incoming: &Payload,
) -> Result<(), Error> {
    for (id, actual) in portfolios(store, incoming.portfolio_ids())? {
        if incoming.portfolio_dependencies.get(&id) != Some(&actual) {
            return Err(Error::Portfolio(id));
        }
    }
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
