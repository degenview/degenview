//! The running terminal, over its local pipe. The market-data methods read only. The trading
//! methods check and submit explicitly reviewed tickets to the already signed-in account.

use super::trading::{Failure, Order, Preview, Receipt};
use super::{Fault, Raw, RawBar, RawSymbol, RawTick};
use degenview_brokers::{Decimal, Side};
use degenview_market_core::{TimeUnit, Timeframe};
use metatrader5::client::{Client, ClientError};
use metatrader5::constants::{OrderFilling, OrderType, Timeframe as Period};
use metatrader5::pipe::PipeTransport;
use metatrader5::structs::{AccountInfo, SymbolInfo};
use metatrader5::terminals::find_running_terminals;
use metatrader5::trade::TradeRequest;
use metatrader5::types::MqlRates;
use std::time::Duration;

/// The longest the terminal is waited for, connecting or answering. Asked for history it does not
/// hold, it downloads it before answering, and answers nothing else meanwhile: decades of weekly
/// bars took a minute and a half. Giving up sooner frees nothing and loses the answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);
/// Windows' `ERROR_SEM_TIMEOUT`: the wait for a pipe the terminal is too busy to take ran out.
const PIPE_STAYED_BUSY: i32 = 121;

struct Mt5(Client<PipeTransport>);

pub fn running() -> bool {
    find_running_terminals().is_ok_and(|running| !running.is_empty())
}

/// Connects to the running terminal at `path`, or to the only one when `path` is empty. The pipe's
/// server is checked to be that terminal, run by this user.
pub fn connect(path: &str) -> Result<Box<dyn Raw>, Fault> {
    let running = find_running_terminals().map_err(|error| Fault::Failed(error.to_string()))?;
    let chosen = if path.is_empty() {
        match running.as_slice() {
            [] => return Err(Fault::NotRunning),
            [only] => only,
            several => {
                let paths = several.iter().map(|one| one.exe_path.clone()).collect();
                return Err(Fault::Several(paths));
            }
        }
    } else {
        running
            .iter()
            .find(|one| one.exe_path.eq_ignore_ascii_case(path))
            .ok_or(Fault::NotRunning)?
    };
    let mut client = Client::connect_to_terminal(&chosen.exe_path, ANSWER_WITHIN).map_err(
        |error| match error {
            // A terminal that has started opens its pipe only once it has loaded.
            ClientError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Fault::NotReady
            }
            other => said(other),
        },
    )?;
    client.handshake().map_err(said)?;
    Ok(Box::new(Mt5(client)))
}

fn said(error: ClientError) -> Fault {
    match &error {
        ClientError::Io(io)
            if io.kind() == std::io::ErrorKind::TimedOut
                || io.raw_os_error() == Some(PIPE_STAYED_BUSY) =>
        {
            Fault::Busy
        }
        _ => Fault::Failed(error.to_string()),
    }
}

/// `answer`, with `otherwise` in place of a refusal: the pipe is fine, the question had no answer.
fn unless_refused<T>(answer: Result<T, ClientError>, otherwise: T) -> Result<T, Fault> {
    match answer {
        Ok(answer) => Ok(answer),
        Err(ClientError::Refused { .. }) => Ok(otherwise),
        Err(error) => Err(said(error)),
    }
}

/// The terminal's period of a length it serves itself (`DataSource::MetaTrader.natives`).
fn period(length: Timeframe) -> Result<Period, Fault> {
    let count = length.count();
    Ok(match (length.unit(), count) {
        (TimeUnit::Minute, 1) => Period::M1,
        (TimeUnit::Minute, 2) => Period::M2,
        (TimeUnit::Minute, 3) => Period::M3,
        (TimeUnit::Minute, 4) => Period::M4,
        (TimeUnit::Minute, 5) => Period::M5,
        (TimeUnit::Minute, 6) => Period::M6,
        (TimeUnit::Minute, 10) => Period::M10,
        (TimeUnit::Minute, 12) => Period::M12,
        (TimeUnit::Minute, 15) => Period::M15,
        (TimeUnit::Minute, 20) => Period::M20,
        (TimeUnit::Minute, 30) => Period::M30,
        (TimeUnit::Hour, 1) => Period::H1,
        (TimeUnit::Hour, 2) => Period::H2,
        (TimeUnit::Hour, 3) => Period::H3,
        (TimeUnit::Hour, 4) => Period::H4,
        (TimeUnit::Hour, 6) => Period::H6,
        (TimeUnit::Hour, 8) => Period::H8,
        (TimeUnit::Hour, 12) => Period::H12,
        (TimeUnit::Day, 1) => Period::D1,
        (TimeUnit::Week, 1) => Period::W1,
        (TimeUnit::Month, 1) => Period::Mn1,
        _ => return Err(Fault::Failed(format!("MetaTrader has no {length} bars"))),
    })
}

fn bars(rates: Result<Vec<MqlRates>, ClientError>) -> Result<Vec<RawBar>, Fault> {
    Ok(unless_refused(rates, Vec::new())?
        .into_iter()
        .map(|rate| RawBar {
            time: rate.time,
            open: rate.open,
            high: rate.high,
            low: rate.low,
            close: rate.close,
            tick_volume: rate.tick_volume,
            real_volume: rate.real_volume,
        })
        .collect())
}

/// The most bars one question asks for.
fn capped(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX).min(100_000)
}

impl Raw for Mt5 {
    fn check_trade(&mut self, order: &Order) -> Result<Preview, Failure> {
        let account = self.trading_account()?;
        let (symbol, volume, filling) = self.trade_rules(order)?;
        let tick = self
            .0
            .symbol_info_tick(&order.symbol)
            .map_err(trade_error)?;
        let price = match order.side {
            Side::Buy => tick.ask,
            Side::Sell => tick.bid,
        };
        if !price.is_finite() || price <= 0.0 || tick.time <= 0 {
            return Err(Failure::Unavailable);
        }
        let request = market_request(order, volume, price, symbol.trade_exemode, filling);
        self.check_request(&request)?;
        Ok(Preview::new(
            order.clone(),
            account.server,
            account.login,
            account.trade_mode == 0,
            price,
            symbol.trade_exemode,
            filling as u32,
        ))
    }

    fn send_trade(
        &mut self,
        review: &Preview,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<Receipt, Failure> {
        let (symbol, volume, filling) = self.trade_rules(&review.order)?;
        if symbol.trade_exemode != review.execution || filling as u32 != review.filling {
            return Err(Failure::Expired);
        }
        let request = market_request(
            &review.order,
            volume,
            review.price,
            review.execution,
            filling,
        );
        self.check_request(&request)?;
        let account = self.trading_account()?;
        if account.login != review.account
            || account.server != review.server
            || (account.trade_mode == 0) != review.demo
            || !still_valid()
        {
            return Err(Failure::Expired);
        }
        let result = self.0.order_send(&request).map_err(|_| Failure::Unknown)?;
        if matches!(result.retcode, 10012 | 10031) {
            return Err(Failure::Unknown);
        }
        Ok(Receipt {
            code: result.retcode,
            order: result.order,
            deal: result.deal,
            volume: result.volume,
            comment: result.comment,
        })
    }
    fn online(&mut self) -> Result<bool, Fault> {
        Ok(self.0.terminal_info().map_err(said)?.connected)
    }

    fn server(&mut self) -> Result<String, Fault> {
        // Only the server's name is taken: the account's number, owner and balance are not read
        // out of the answer.
        Ok(self.0.account_info().map_err(said)?.server)
    }

    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault> {
        Ok(self
            .0
            .symbols_get()
            .map_err(said)?
            .into_iter()
            .map(|symbol| RawSymbol {
                tick_size: if symbol.trade_tick_size > 0.0 {
                    symbol.trade_tick_size
                } else {
                    symbol.point
                },
                name: symbol.name,
                description: symbol.description,
                path: symbol.path,
                base: symbol.currency_base,
                currency: symbol.currency_profit,
                digits: symbol.digits,
                visible: symbol.visible,
            })
            .collect())
    }

    fn select(&mut self, name: &str) -> Result<bool, Fault> {
        unless_refused(self.0.symbol_select(name, true).map(|()| true), false)
    }

    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault> {
        let tick = unless_refused(self.0.symbol_info_tick(name).map(Some), None)?;
        Ok(tick
            .filter(|tick| tick.time > 0)
            .map(|tick| RawTick {
                time: tick.time,
                // Exchange instruments have a last trade; currencies only quotes.
                price: if tick.last > 0.0 { tick.last } else { tick.bid },
                bid: tick.bid,
                ask: tick.ask,
            })
            .filter(|tick| tick.price > 0.0))
    }

    fn newest(
        &mut self,
        name: &str,
        length: Timeframe,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        let period = period(length)?;
        bars(self.0.copy_rates_from_pos(name, period, 0, capped(count)))
    }

    fn up_to(
        &mut self,
        name: &str,
        length: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        let period = period(length)?;
        bars(self.0.copy_rates_from(name, period, time, capped(count)))
    }
}

fn trade_error(error: ClientError) -> Failure {
    Failure::Terminal(error.to_string())
}

impl Mt5 {
    fn trading_account(&mut self) -> Result<AccountInfo, Failure> {
        let terminal = self.0.terminal_info().map_err(trade_error)?;
        if !terminal.connected {
            return Err(Failure::Unavailable);
        }
        let account = self.0.account_info().map_err(trade_error)?;
        if terminal.tradeapi_disabled
            || !terminal.trade_allowed
            || !account.trade_allowed
            || !account.trade_expert
            || account.login <= 0
            || account.server.is_empty()
        {
            return Err(Failure::Permission);
        }
        Ok(account)
    }

    fn trade_rules(&mut self, order: &Order) -> Result<(SymbolInfo, f64, OrderFilling), Failure> {
        let symbol = self.0.symbol_info(&order.symbol).map_err(trade_error)?;
        if symbol.name != order.symbol {
            return Err(Failure::Unavailable);
        }
        let decimal = |value: f64| {
            value
                .to_string()
                .parse::<Decimal>()
                .map_err(|_| Failure::Volume)
        };
        let min = decimal(symbol.volume_min)?;
        let max = decimal(symbol.volume_max)?;
        let step = decimal(symbol.volume_step)?;
        if step <= Decimal::ZERO
            || order.lots < min
            || order.lots > max
            || order.lots.checked_rem(step) != Some(Decimal::ZERO)
        {
            return Err(Failure::Volume);
        }
        let volume = order
            .lots
            .to_string()
            .parse()
            .map_err(|_| Failure::Volume)?;
        let filling = match symbol.trade_exemode {
            0 | 1 => OrderFilling::Fok,
            2 | 3 if symbol.filling_mode & 1 != 0 => OrderFilling::Fok,
            2 | 3 if symbol.filling_mode & 2 != 0 => OrderFilling::Ioc,
            3 => OrderFilling::Return,
            _ => return Err(Failure::Unavailable),
        };
        Ok((symbol, volume, filling))
    }

    fn check_request(&mut self, request: &TradeRequest) -> Result<(), Failure> {
        let check = self.0.order_check(request).map_err(trade_error)?;
        if check.is_valid() {
            Ok(())
        } else {
            Err(Failure::Rejected(format!(
                "{} ({})",
                check.comment, check.retcode
            )))
        }
    }
}

fn market_request(
    order: &Order,
    volume: f64,
    price: f64,
    execution: u32,
    filling: OrderFilling,
) -> TradeRequest {
    let side = match order.side {
        Side::Buy => OrderType::Buy,
        Side::Sell => OrderType::Sell,
    };
    let mut request = TradeRequest::market(
        &order.symbol,
        side,
        volume,
        if execution == 2 { 0.0 } else { price },
    );
    request.type_filling = filling;
    request.comment = "DegenView".to_owned();
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metatrader_market_execution_leaves_price_unset_and_keeps_the_reviewed_side() {
        let order = Order {
            symbol: "EURUSD.a".to_owned(),
            side: Side::Sell,
            lots: Decimal::new(1, 2),
        };
        let market = market_request(&order, 0.01, 1.2, 2, OrderFilling::Ioc);
        assert_eq!(market.price, 0.0);
        assert_eq!(market.symbol, "EURUSD.a");
        assert_eq!(market.order_type, OrderType::Sell);
        assert_eq!(market.type_filling, OrderFilling::Ioc);
        let instant = market_request(&order, 0.01, 1.2, 1, OrderFilling::Fok);
        assert_eq!(instant.price, 1.2);
    }
}
