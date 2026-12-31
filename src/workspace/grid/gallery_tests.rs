//! Pictures of the chart grid as the workspace draws it, for a person to look at. Run by hand:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib chart_grid_gallery -- --ignored`.

use crate::host::paper::PaperHost;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::service::image::loader;
use crate::service::work_queue::wait_until;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{self, AppTheme};
use crate::workspace::ChartWorkspace;
use crate::workspace::test_support::empty_workspace;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use eframe::egui::{self, Event, Pos2, Vec2, vec2};
use std::time::{Duration, Instant};

const HOUR: i64 = 3_600_000;
const RSI: &str =
    "//@version=6\nindicator(\"RSI\")\nplot(ta.rsi(close, 14))\nhline(70)\nhline(30)\n";

/// Hourly candles up to this hour that wander to `last`, a bar moving about `step` of its price.
/// The shape is the same on every run.
fn candles(last: f64, step: f64) -> Vec<Kline> {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut wander = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f64 / (1_u64 << 24) as f64 - 0.5
    };
    let now = crate::clock::now_ms();
    let newest = now - now.rem_euclid(HOUR);
    let mut close = last;
    let mut bars: Vec<Kline> = (0..400)
        .map(|back| {
            let open = close * (1.0 + wander() * 2.0 * step);
            let bar = Kline {
                open_time: newest - back * HOUR,
                close_time: newest - back * HOUR + HOUR - 1,
                open,
                high: open.max(close) * (1.0 + wander().abs() * step),
                low: open.min(close) * (1.0 - wander().abs() * step),
                close,
                volume: 100.0 + wander().abs() * 900.0,
            };
            close = open;
            bar
        })
        .collect();
    bars.reverse();
    bars
}

/// A grid on a window of its own.
struct Grid {
    screen: Screen,
    workspace: ChartWorkspace,
    paper: PaperHost,
}

impl Grid {
    fn new(size: Vec2, theme: AppTheme, markets: &[(DataSource, &str, f64)]) -> Self {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::HOUR_1;
        let screen = Screen::new(size);
        egui_extras::install_image_loaders(&screen.ctx);
        loader::install(&screen.ctx);
        theme::apply(&screen.ctx, theme);
        for (source, symbol, last) in markets {
            let id = workspace
                .add_chart_for(&InstrumentId::new(*source, *symbol), &screen.ctx)
                .chart_id;
            let index = workspace.chart_index(id).expect("the chart");
            workspace.charts[index].candles = candles(*last, 0.004);
            workspace.charts[index].loading = false;
        }
        workspace.focused = workspace.charts.first().map(|chart| chart.id);
        let paper = PaperHost::load(workspace.store.clone());
        let mut grid = Self {
            screen,
            workspace,
            paper,
        };
        // The logos come over the network. A market whose logo does not keeps its initials.
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_millis(1500) {
            grid.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
        grid
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let (workspace, paper) = (&mut self.workspace, &mut self.paper);
        self.screen.run(events, |ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| {
                    let window = ui.max_rect();
                    workspace.render_grid(ui, paper, window);
                });
        })
    }

    /// Saves the grid as `name` with the pointer where it is told to be.
    fn save(&mut self, name: &str, pointer: Option<Pos2>) {
        self.frame(vec![
            pointer.map_or(Event::PointerGone, Event::PointerMoved),
        ]);
        for _ in 0..8 {
            self.frame(Vec::new());
        }
        let last = self.frame(Vec::new());
        self.screen.save(name, last);
    }

    /// The rightmost control of chart `index`'s header: the card's own buttons.
    fn buttons(&self, index: usize) -> egui::Rect {
        let controls = self.workspace.charts[index].chart.header_control_rects();
        controls
            .into_iter()
            .max_by(|a, b| a.right().total_cmp(&b.right()))
            .expect("the header was drawn")
    }
}

#[test]
#[ignore = "writes images for a person to look at"]
fn chart_grid_gallery() {
    if gallery_dir().is_none() {
        return;
    }
    let _theme = theme::RestoreDefaultTheme;
    for (look, theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        let mut grid = Grid::new(
            vec2(1140.0, 620.0),
            theme,
            &[
                (DataSource::Binance, "BTCUSDT", 47_215.31),
                (DataSource::Coinbase, "ETH-USD", 2_481.07),
                (DataSource::Alpaca, "AAPL", 266.1),
            ],
        );
        grid.workspace.charts[0].scale_mode = PriceScaleMode::Logarithmic;
        grid.workspace
            .add_card(PortfolioCard::new(CardKind::Allocation, None));
        grid.workspace.focused = Some(grid.workspace.charts[0].id);
        grid.save(&format!("grid-{look}"), None);
        let first = grid.workspace.charts[0].chart.body_rect();
        grid.save(
            &format!("grid-hover-{look}"),
            Some(first.center() + vec2(-60.0, 20.0)),
        );
        let star = grid.buttons(0).left_center() + vec2(12.0, 0.0);
        grid.save(&format!("grid-hover-star-{look}"), Some(star));
        let last = grid.workspace.charts.len() - 1;
        let card = egui::pos2(grid.screen.size.x - 200.0, grid.screen.size.y - 120.0);
        assert!(grid.workspace.charts[last].card.is_some());
        grid.save(&format!("grid-hover-portfolio-{look}"), Some(card));

        // The trade pills beside the price axis, and a script's pane under the bars.
        let mut busy = Grid::new(
            vec2(1140.0, 420.0),
            theme,
            &[
                (DataSource::Binance, "BTCUSDT", 47_215.31),
                (DataSource::Binance, "ETHUSDT", 2_481.07),
            ],
        );
        busy.workspace.charts[0].chart.paper.trading_enabled = true;
        let chart = &mut busy.workspace.charts[1].chart;
        let script = chart.add_pine_instance(None, "RSI", RSI);
        wait_until("the script never ran", || {
            busy.frame(Vec::new());
            let chart = &busy.workspace.charts[1].chart;
            chart.pine_status(script).is_some()
        });
        busy.save(&format!("busy-{look}"), None);
        let first = busy.workspace.charts[0].chart.body_rect();
        busy.save(&format!("busy-hover-{look}"), Some(first.center()));

        // As narrow as cards get in a grid of many.
        let mut narrow = Grid::new(
            vec2(560.0, 420.0),
            theme,
            &[
                (DataSource::Binance, "BTCUSDT", 47_215.31),
                (DataSource::Coinbase, "ETH-USD", 2_481.07),
                (DataSource::Binance, "SOLUSDT", 98.44),
                (DataSource::Alpaca, "AAPL", 266.1),
            ],
        );
        narrow.save(&format!("narrow-{look}"), None);
        let first = narrow.workspace.charts[0].chart.body_rect();
        narrow.save(&format!("narrow-hover-{look}"), Some(first.center()));
    }
}
