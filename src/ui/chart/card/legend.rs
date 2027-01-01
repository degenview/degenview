//! The card's indicator legend: the rows of both kinds of indicator, and where they stand.

use super::frame::{FrameData, FrameLayout};
use super::*;
use crate::model::BuiltIn;
use crate::model::chart::canvas::StatusItem;
use crate::model::chart::legend::{Mark, Row, built_in_row, inputs_text, script_values};
use crate::model::chart::value_format::ValueFormat;
use crate::ui::chart::indicator_action::Action;
use crate::ui::chart::legend::{Look, Outcome, Plan, ROW_HEIGHT, Stack};
use std::time::Instant;

/// How far under a pane's top edge its row starts, where the pane has that room to spare.
const PANE_INSET: f32 = 4.0;

/// The indicator legend as the card keeps it between frames.
#[derive(Default)]
pub(super) struct LegendState {
    /// Folded away by its toggle.
    pub(super) collapsed: bool,
    /// Where it took the pointer last frame.
    pub(super) covered: Vec<Rect>,
    pub(super) press: PressClaim,
    #[cfg(test)]
    pub(super) toggle: Option<Rect>,
    /// The menu a row asked for: an indicator's, or the status line's.
    pub(super) menu: Option<(Option<IndicatorKey>, Pos2)>,
    /// The script whose settings are up.
    pub(super) configuring: Option<u64>,
}

impl ChartCard {
    /// The colours the legend takes from the chart it labels.
    pub(super) fn legend_look(&self, data: &FrameData, style: &CanvasStyle) -> Look {
        let colors = self.bar_colors(
            data.chart_type,
            bar_colors::under_readouts(style),
            style.text_color,
        );
        Look {
            text: style.text_color,
            fill: style.fill.foot(),
            up: colors.up,
            down: colors.down,
        }
    }

    /// The legend of this frame: the price chart's rows from `top` down, then each pane's. The
    /// values are those of the bar at `index`; `series` covers every bar.
    pub(super) fn legend_plan(
        &self,
        data: &FrameData,
        layout: &FrameLayout,
        index: Option<usize>,
        series: &IndicatorSeries,
        top: f32,
    ) -> Plan {
        let plot = layout.plot;
        let bar = index.and_then(|index| data.bars.get(index));
        let bar = bar.map(|candle| (candle, candle.close >= candle.open));
        // A line chart has no volume to read, and neither has a market that states none.
        let no_volume = data.line || !self.has_volume(data.source);
        let mut rows: Vec<Row> = BuiltIn::ALL
            .into_iter()
            .filter(|kind| kind.applied(data.indicators))
            .map(|kind| {
                let bar = bar.filter(|_| kind != BuiltIn::Volume || !no_volume);
                built_in_row(
                    kind,
                    data.indicators,
                    series,
                    index,
                    bar,
                    self.price_format(),
                )
            })
            .collect();
        let in_pane = |id: u64| layout.pane_outputs.iter().any(|(pane, _)| *pane == id);
        let instances = data.scripts.unwrap_or(&self.instances);
        let pending = if data.scripts.is_some() {
            &[]
        } else {
            self.setup.pending.as_slice()
        };
        rows.extend(
            instances
                .iter()
                .filter(|instance| !in_pane(instance.id))
                .map(|instance| self.script_row(data, instance, index, false)),
        );
        rows.extend(
            pending
                .iter()
                .filter(|pending| !in_pane(pending.id))
                .map(|pending| pending_row(pending.id, &pending.name)),
        );
        let price_area = Rect::from_min_max(
            Pos2::new(plot.left(), top.min(plot.bottom())),
            Pos2::new(
                plot.right(),
                if layout.main_visible {
                    plot.bottom()
                } else {
                    top.min(plot.bottom())
                },
            ),
        );
        let mut stacks = vec![Stack {
            pane: None,
            area: price_area,
            rows,
        }];

        for (rect, (id, _)) in layout.pane_rects.iter().zip(&layout.pane_outputs) {
            let row = match instances.iter().find(|instance| instance.id == *id) {
                Some(instance) => self.script_row(data, instance, index, true),
                None => match pending.iter().find(|pending| pending.id == *id) {
                    Some(pending) => pending_row(*id, &pending.name),
                    None => continue,
                },
            };
            let inset = (rect.height() - ROW_HEIGHT).clamp(0.0, PANE_INSET);
            stacks.push(Stack {
                pane: Some(*id),
                area: Rect::from_min_max(
                    Pos2::new(rect.left(), rect.top() + inset),
                    Pos2::new(plot.right(), rect.bottom()),
                ),
                rows: vec![row],
            });
        }
        let canvas = &self.appearance.canvas;
        for row in stacks.iter_mut().flat_map(|stack| &mut stack.rows) {
            if !canvas.writes(StatusItem::Titles) {
                row.title.clear();
            }
            if !canvas.writes(StatusItem::Inputs) {
                row.inputs.clear();
            }
            if !canvas.writes(StatusItem::Values) {
                row.values.clear();
            }
        }
        Plan {
            stacks,
            collapsed: self.legend.collapsed,
        }
    }

    fn script_row(
        &self,
        data: &FrameData,
        instance: &PineInstance,
        index: Option<usize>,
        in_pane: bool,
    ) -> Row {
        let declared = data
            .frozen_declared
            .and_then(|frozen| frozen.get(&instance.id))
            .map_or_else(|| self.declaration(instance), Arc::clone);
        let full_title = declared
            .title
            .clone()
            .unwrap_or_else(|| instance.name.clone());
        let title = declared
            .short_title
            .clone()
            .unwrap_or_else(|| full_title.clone());
        // A script that forces visuals onto the price chart has two outputs: the pane's holds
        // every plot.
        let output = data
            .outputs
            .iter()
            .filter(|(_, _, id)| *id == instance.id)
            .min_by_key(|(output, _, _)| output.overlay)
            .map(|(output, _, _)| output);
        let inherited = if in_pane {
            PriceFormat::AUTO
        } else {
            self.price_format()
        };
        let format =
            ValueFormat::declared(declared.format.as_deref(), declared.precision, inherited);
        let values = match (index, output) {
            (Some(index), Some(output)) if instance.visible => {
                script_values(output, data.bars.len(), index, format)
            }
            _ => Vec::new(),
        };
        // A mark reports the live run, which a picture does not show.
        let mark = if data.scripts.is_some() {
            None
        } else if self
            .pine_status(instance.id)
            .is_some_and(|status| status.error.is_some())
        {
            Some(Mark::Warning)
        } else {
            self.pine_busy(instance.id, Instant::now())
                .then_some(Mark::Busy)
        };
        Row {
            key: IndicatorKey::Script(instance.id),
            title,
            full_title,
            inputs: inputs_text(&declared.schema, &instance.input_values()),
            values,
            visible: instance.visible,
            pending: false,
            mark,
            has_settings: true,
            has_source: instance.saved_script_id().is_some(),
            removable: instance.id != PREVIEW_INSTANCE,
        }
    }

    /// Takes what the legend asked for this frame.
    pub(super) fn apply_legend(
        &mut self,
        ctx: &egui::Context,
        outcome: Outcome,
        pointer: &mut ChartPointer,
    ) {
        self.legend.covered = outcome.covered;
        #[cfg(test)]
        {
            self.legend.toggle = outcome.toggle;
        }
        pointer.on_control |= self.legend_takes_pointer(ctx);
        if let Some(action) = outcome.action {
            pointer.overlay_action = Some(action);
        }
        if let Some(id) = outcome.source {
            pointer.overlay_action = Some(Action::OpenSource(id));
        }
        if outcome.toggled {
            self.legend.collapsed = !self.legend.collapsed;
            ctx.request_repaint();
        }
        // The menu opens from the next frame's request, as an alert tag's does.
        // The preview's script has no menu: everything in it takes the script off or moves it.
        let menu = outcome
            .menu
            .filter(|(key, _)| *key != IndicatorKey::Script(PREVIEW_INSTANCE))
            .map(|(key, at)| (Some(key), at))
            .or(outcome.status_menu.map(|at| (None, at)));
        if let Some(menu) = menu {
            self.legend.menu = Some(menu);
            ctx.request_repaint();
        }
    }

    /// Whether the pointer is the legend's and not the chart's under it: resting on a row, or held
    /// down since a press on one. A drag begun on the plot stays the chart's as it crosses a row.
    pub(super) fn legend_takes_pointer(&mut self, ctx: &egui::Context) -> bool {
        self.legend.press.holds(ctx, &self.legend.covered)
    }

    /// Whether the pointer was last frame on a row, its pill or the legend's toggle.
    pub(super) fn legend_has_pointer(&self, ctx: &egui::Context) -> bool {
        ctx.pointer_latest_pos()
            .is_some_and(|at| self.legend.covered.iter().any(|rect| rect.contains(at)))
    }

    /// The script whose settings popover is up, so its row keeps its buttons.
    pub fn set_configuring(&mut self, script: Option<u64>) {
        self.legend.configuring = script;
    }

    /// Where rows, pills and the toggle stood last frame, for tests that press their buttons.
    #[cfg(test)]
    pub fn legend_rects(&self) -> &[Rect] {
        &self.legend.covered
    }

    pub fn legend_collapsed(&self) -> bool {
        self.legend.collapsed
    }

    pub fn set_legend_collapsed(&mut self, collapsed: bool) {
        self.legend.collapsed = collapsed;
    }
}

/// The row of a script that waits for its inputs and is not on the chart yet.
fn pending_row(id: u64, name: &str) -> Row {
    Row {
        key: IndicatorKey::Script(id),
        title: name.to_owned(),
        full_title: name.to_owned(),
        inputs: String::new(),
        values: Vec::new(),
        visible: true,
        pending: true,
        mark: Some(Mark::Busy),
        has_settings: false,
        has_source: false,
        removable: true,
    }
}
