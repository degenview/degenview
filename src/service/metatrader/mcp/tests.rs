use super::*;
use degenview_market_core::market::metatrader::Kind;
use std::sync::{Arc, Mutex};

/// A server with hourly bars from `first`, one every hour, asked by name.
#[derive(Default)]
struct Server {
    listed: Vec<&'static str>,
    first: i64,
    last: i64,
    /// Ranges are answered as not downloaded yet.
    downloading: bool,
    asked: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Call for Server {
    fn names(&mut self) -> Result<Vec<String>, Fault> {
        Ok(self.listed.iter().map(|name| (*name).to_owned()).collect())
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, Fault> {
        self.asked
            .lock()
            .unwrap()
            .push((tool.to_owned(), arguments.clone()));
        Ok(match tool {
            "get_chart_history" => {
                let from = seconds(arguments["datetime_from"].as_str().unwrap()).unwrap();
                let to = seconds(arguments["datetime_to"].as_str().unwrap()).unwrap();
                let bars: Vec<Value> = if self.downloading {
                    Vec::new()
                } else {
                    (self.first..=self.last)
                        .step_by(3_600)
                        .filter(|time| *time >= from && *time < to)
                        .map(|time| {
                            json!({"time": written(time), "open": 1.0, "high": 2.0,
                                   "low": 0.5, "close": 1.5, "tick_volume": 7})
                        })
                        .collect()
                };
                json!({"ok": !self.downloading, "data_available_from": written(self.first),
                       "history": bars})
                .to_string()
            }
            "get_marketwatch_symbols" => {
                let gold = json!({"symbol": "XAUUSD", "sector": "Commodities",
                    "calculation_mode": "cfd leverage", "point": 0.01, "digits": 2});
                if arguments["include_hidden"] == true {
                    json!({"symbols": [gold, {"symbol": "EURUSD", "sector": "Currency",
                        "calculation_mode": "forex", "point": 0.00001}]})
                } else {
                    // Past the catalog's cap, and watched.
                    json!({"symbols": [{"symbol": "ZM", "sector": "Technology",
                        "calculation_mode": "exchange stocks", "selected": true}]})
                }
                .to_string()
            }
            "add_marketwatch_symbol" if arguments["symbol"] == "EURUSD" => {
                "market watch symbol added".to_owned()
            }
            "add_marketwatch_symbol" => "symbol not found".to_owned(),
            "terminal_get_info" => json!({"terminal": {"mcp_trade_allowed": true,
                "connection": {"state": "synchronized"}}})
            .to_string(),
            _ => String::new(),
        })
    }
}

const HOUR: i64 = 3_600;

fn mcp(server: Server) -> Mcp {
    Mcp::new(Box::new(server)).unwrap()
}

/// A server with `hours` of bars ending now.
fn history(hours: i64) -> Server {
    let last = crate::clock::now_ms() / 1_000 / HOUR * HOUR;
    Server {
        listed: vec!["get_chart_history"],
        first: last - (hours - 1) * HOUR,
        last,
        ..Server::default()
    }
}

#[test]
fn the_newest_bars_are_asked_without_a_limit_and_include_the_forming_one() {
    let server = history(100_000);
    let (last, asked) = (server.last, server.asked.clone());
    let bars = mcp(server)
        .newest("EURUSD", Timeframe::HOUR_1, 500)
        .unwrap();
    assert_eq!(bars.len(), 500);
    assert_eq!(bars.last().unwrap().time, last);
    assert!(
        asked
            .lock()
            .unwrap()
            .iter()
            .all(|(_, arguments)| arguments.get("limit").is_none())
    );
}

#[test]
fn a_range_is_widened_until_it_holds_enough_or_reaches_the_first_bar() {
    // Weekly gaps are not modelled: a sparse series is one with bars far apart from the request.
    let server = history(2_000);
    let asked = server.asked.clone();
    let mut mcp = mcp(server);
    let bars = mcp.up_to(
        "EURUSD",
        Timeframe::HOUR_1,
        crate::clock::now_ms() / 1_000,
        5_000,
    );
    assert_eq!(bars.unwrap().len(), 2_000, "all there is, asked once");
    assert_eq!(asked.lock().unwrap().len(), 1);

    let mut server = history(2_000);
    // The market shut a month ago: the first range holds nothing.
    server.last -= 30 * 24 * HOUR;
    let asked = server.asked.clone();
    let bars = self::mcp(server)
        .newest("EURUSD", Timeframe::HOUR_1, 10)
        .unwrap();
    assert_eq!(bars.len(), 10);
    assert!(asked.lock().unwrap().len() > 1);
}

#[test]
fn bars_still_downloading_do_not_end_the_history() {
    let mut server = history(10);
    server.downloading = true;
    let now = server.last;
    let mut mcp = mcp(server);
    assert_eq!(mcp.newest("EURUSD", Timeframe::HOUR_1, 5), Ok(Vec::new()));
    assert_eq!(
        mcp.up_to("EURUSD", Timeframe::HOUR_1, now, 5),
        Err(Fault::Busy)
    );
    // Before the first bar there is, nothing is coming.
    let before_it = now - 1_000 * 24 * HOUR;
    assert_eq!(
        mcp.up_to("EURUSD", Timeframe::HOUR_1, before_it, 5),
        Ok(Vec::new())
    );
}

#[test]
fn symbols_past_the_catalogs_cap_are_taken_from_market_watch_and_sorted_by_kind() {
    let mut mcp = mcp(Server {
        listed: vec!["get_marketwatch_symbols", "add_marketwatch_symbol"],
        ..Server::default()
    });
    let symbols = mcp.symbols().unwrap();
    let kinds: Vec<(&str, Kind, bool)> = symbols
        .iter()
        .map(|symbol| {
            (
                symbol.name.as_str(),
                Kind::of_path(&symbol.path),
                symbol.visible,
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("EURUSD", Kind::Forex, false),
            ("XAUUSD", Kind::Commodity, false),
            ("ZM", Kind::Stock, true),
        ]
    );
    assert_eq!(mcp.select("EURUSD"), Ok(true));
    assert_eq!(mcp.select("NOSUCH"), Ok(false));
}

#[test]
fn a_tool_is_found_by_whichever_name_the_build_gives_it() {
    let mut mcp = mcp(Server {
        listed: vec!["terminal_get_info"],
        ..Server::default()
    });
    assert_eq!(mcp.online(), Ok(true));
    assert_eq!(mcp.may_trade(), Ok(true));
    assert!(matches!(mcp.symbols(), Err(Fault::Failed(_))));
}
