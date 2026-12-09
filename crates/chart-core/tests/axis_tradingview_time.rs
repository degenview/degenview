//! The labels TradingView drew for the same bars, read from its chart on 2026-12-02 (AAPL, time zone
//! UTC, a 12 point font): the bars' times, the width it measured for each distinct label, and the
//! bars it labelled at several zoom levels (`index:label`, the first bar being 0).
//!
//! TradingView weighs its first bar from the bar before it, which it does not hand out, so the first
//! bar is left out of the comparison.

use degenview_chart_core::axis::time::{Cadence, TimeAxis, hour24};
use std::collections::HashMap;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

struct Fixture {
    cadence: Cadence,
    /// The first bar's open time, in seconds.
    first: i64,
    /// Minutes from each bar to the next, `D<n>` being `n` times 1440.
    gaps: &'static str,
    widths: &'static [(&'static str, f32)],
    /// Zoom (points a bar) and the labelled bars at it.
    zooms: &'static [(f32, &'static str)],
    /// Bars at the right edge left out of the comparison: TradingView's marks run on into the
    /// future there, and what is kept near the edge depends on them.
    edge: usize,
}

/// The open time of every bar, in seconds. The first token of `gaps` is the first bar's own 0.
fn times(fixture: &Fixture) -> Vec<i64> {
    let mut time = fixture.first;
    let mut times = vec![time];
    for token in fixture.gaps.split(',').skip(1) {
        if let Some(count) = token.strip_prefix('M') {
            // Monthly candles open on the first of the month, which is not a fixed number of days.
            for _ in 0..count.parse::<usize>().unwrap() {
                let (year, month, _) =
                    degenview_market_core::calendar::civil_from_days(time / 86_400);
                let (year, month) = if month == 12 {
                    (year + 1, 1)
                } else {
                    (year, month + 1)
                };
                time = degenview_market_core::calendar::days_from_civil(year, month, 1) * 86_400;
                times.push(time);
            }
        } else if let Some(count) = token.strip_prefix('D') {
            for _ in 0..count.parse::<usize>().unwrap() {
                time += 86_400;
                times.push(time);
            }
        } else {
            time += token.parse::<i64>().unwrap() * 60;
            times.push(time);
        }
    }
    times
}

fn check(fixture: &Fixture) {
    let bars = times(fixture);
    let axis = TimeAxis::new(&bars, fixture.cadence);
    let widths: HashMap<&str, f32> = fixture.widths.iter().copied().collect();
    for (spacing, expected) in fixture.zooms {
        let mut clock = hour24;
        let selection = axis.select(
            *spacing,
            12.0,
            &MONTHS,
            &mut |text| {
                *widths
                    .get(text)
                    .unwrap_or_else(|| panic!("no width for {text}"))
            },
            &mut clock,
        );
        let mut clock = hour24;
        let drawn: Vec<String> = axis
            .labels(&selection, 0, bars.len() - 1, &MONTHS, &mut clock)
            .into_iter()
            .filter(|label| label.index > 0 && label.index + fixture.edge < bars.len())
            .map(|label| format!("{}:{}", label.index, label.text))
            .collect();
        assert_eq!(
            drawn.join(","),
            without_first(expected),
            "{:?} at {spacing} points a bar",
            fixture.cadence
        );
    }
}

/// `expected` without its entry for the first bar, whose `index:label` pairs are split at the
/// commas that start a new index.
fn without_first(expected: &str) -> String {
    let mut entries: Vec<String> = Vec::new();
    for part in expected.split(',') {
        let starts_entry = part
            .split(':')
            .next()
            .is_some_and(|head| head.chars().all(|c| c.is_ascii_digit()) && part.contains(':'));
        if starts_entry || entries.is_empty() {
            entries.push(part.to_owned());
        } else if let Some(last) = entries.last_mut() {
            last.push(',');
            last.push_str(part);
        }
    }
    entries
        .into_iter()
        .filter(|entry| !entry.starts_with("0:"))
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn an_hourly_chart_is_labelled_as_tradingview_labels_it() {
    check(&HOURLY);
}

#[test]
fn a_monthly_chart_is_labelled_as_tradingview_labels_it() {
    check(&MONTHLY);
}

#[test]
fn a_daily_chart_is_labelled_as_tradingview_labels_it() {
    check(&DAILY);
}

const HOURLY: Fixture = Fixture {
    edge: 0,
    cadence: Cadence::Hours,
    first: 1_790_793_000,
    gaps: "0,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,4020,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,3960,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,2520,60,60,60,4140,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60,60,60,60,60,60,1080,60",
    widths: &[
        ("2", 7.56),
        ("3", 7.56),
        ("4", 7.56),
        ("5", 7.56),
        ("6", 7.56),
        ("7", 7.56),
        ("8", 7.56),
        ("9", 7.56),
        ("10", 15.12),
        ("11", 15.12),
        ("12", 15.12),
        ("13", 15.12),
        ("14", 15.12),
        ("15", 15.12),
        ("16", 15.12),
        ("17", 15.12),
        ("18", 15.12),
        ("19", 15.12),
        ("20", 15.12),
        ("21", 15.12),
        ("22", 15.12),
        ("23", 15.12),
        ("24", 15.12),
        ("25", 15.12),
        ("26", 15.12),
        ("27", 15.12),
        ("28", 15.12),
        ("29", 15.12),
        ("30", 15.12),
        ("18:30", 33.8),
        ("19:30", 33.8),
        ("14:30", 33.8),
        ("15:30", 33.8),
        ("16:30", 33.8),
        ("17:30", 33.8),
        ("20:30", 33.8),
        ("Oct", 20.45),
        ("Nov", 22.27),
        ("Dec", 22.29),
    ],
    zooms: &[
        (0.2, "156:Nov"),
        (1.0, "2:Oct,156:Nov,293:Dec"),
        (
            3.0,
            "2:Oct,23:6,44:9,65:14,86:19,107:22,128:27,156:Nov,177:5,198:10,219:13,240:18,261:23,293:Dec",
        ),
        (
            6.0,
            "2:Oct,16:5,30:7,44:9,58:13,72:15,86:19,100:21,114:23,128:27,142:29,156:Nov,170:4,184:6,198:10,212:12,226:16,240:18,254:20,268:24,282:27,293:Dec,307:3",
        ),
        (
            12.0,
            "2:Oct,9:2,16:5,23:6,30:7,37:8,44:9,51:12,58:13,65:14,72:15,79:16,86:19,93:20,100:21,107:22,114:23,121:26,128:27,135:28,142:29,149:30,156:Nov,163:3,170:4,177:5,184:6,191:9,198:10,205:11,212:12,219:13,226:16,233:17,240:18,247:19,254:20,261:23,268:24,275:25,282:27,293:Dec,300:2,307:3",
        ),
        (
            40.0,
            "0:18:30,2:Oct,4:15:30,7:18:30,9:2,11:15:30,14:18:30,16:5,18:15:30,21:18:30,23:6,25:15:30,28:18:30,30:7,32:15:30,35:18:30,37:8,39:15:30,42:18:30,44:9,46:15:30,49:18:30,51:12,53:15:30,56:18:30,58:13,60:15:30,63:18:30,65:14,67:15:30,70:18:30,72:15,74:15:30,77:18:30,79:16,81:15:30,84:18:30,86:19,88:15:30,91:18:30,93:20,95:15:30,98:18:30,100:21,102:15:30,105:18:30,107:22,109:15:30,112:18:30,114:23,116:15:30,119:18:30,121:26,123:15:30,126:18:30,128:27,130:15:30,133:18:30,135:28,137:15:30,140:18:30,142:29,144:15:30,147:18:30,149:30,151:15:30,154:18:30,156:Nov,160:18:30,163:3,167:18:30,170:4,174:18:30,177:5,181:18:30,184:6,188:18:30,191:9,195:18:30,198:10,202:18:30,205:11,209:18:30,212:12,216:18:30,219:13,223:18:30,226:16,230:18:30,233:17,237:18:30,240:18,244:18:30,247:19,251:18:30,254:20,258:18:30,261:23,265:18:30,268:24,272:18:30,275:25,279:18:30,282:27,286:30,290:18:30,293:Dec,297:18:30,300:2,304:18:30,307:3",
        ),
    ],
};

const DAILY: Fixture = Fixture {
    edge: 0,
    cadence: Cadence::Days,
    first: 1_758_585_600,
    gaps: "0,D3,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D2,2880,4320,D4,4320,D4,4320,D4,4320,D2,2880,4320,D2,2880,4320,D4,4320,D4,5760,D3,4320,D4,4320,D4,4320,D4,5760,D3,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D3,5760,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,5760,D3,4320,D4,4320,D4,4320,D3,5760,D4,4320,D3,5760,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,5760,D3,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D4,4320,D2,2880,4320,D4,4320,D4,4320,D4,4320,D3,5760,D3,5760,D4,4320,D4,5760,D3,4320,D4,4320,D3",
    widths: &[
        ("2", 7.56),
        ("3", 7.56),
        ("4", 7.56),
        ("5", 7.56),
        ("6", 7.56),
        ("7", 7.56),
        ("8", 7.56),
        ("9", 7.56),
        ("10", 15.12),
        ("11", 15.12),
        ("12", 15.12),
        ("13", 15.12),
        ("14", 15.12),
        ("15", 15.12),
        ("16", 15.12),
        ("17", 15.12),
        ("18", 15.12),
        ("19", 15.12),
        ("20", 15.12),
        ("21", 15.12),
        ("22", 15.12),
        ("23", 15.12),
        ("24", 15.12),
        ("25", 15.12),
        ("26", 15.12),
        ("27", 15.12),
        ("28", 15.12),
        ("29", 15.12),
        ("30", 15.12),
        ("31", 15.12),
        ("2026", 30.23),
        ("2027", 30.23),
        ("Oct", 20.45),
        ("Nov", 22.27),
        ("Dec", 22.29),
        ("Feb", 21.09),
        ("Mar", 21.68),
        ("Apr", 19.98),
        ("May", 23.39),
        ("Jun", 20.46),
        ("Jul", 16.49),
        ("Aug", 22.11),
        ("Sep", 21.83),
    ],
    zooms: &[
        (0.2, "70:2026"),
        (1.0, "70:2026,193:Jul,321:2027"),
        (
            3.0,
            "6:Oct,29:Nov,48:Dec,70:2026,90:Feb,109:Mar,131:Apr,152:May,172:Jun,193:Jul,215:Aug,236:Sep,257:Oct,279:Nov,299:Dec,321:2027,340:Feb",
        ),
        (
            12.0,
            "6:Oct,29:Nov,48:Dec,70:2026,90:Feb,109:Mar,131:Apr,152:May,172:Jun,193:Jul,215:Aug,236:Sep,257:Oct,279:Nov,299:Dec,321:2027,340:Feb",
        ),
        (
            40.0,
            "0:23,2:25,4:29,6:Oct,8:3,10:7,12:9,14:13,16:15,18:17,20:21,22:23,24:27,26:29,29:Nov,31:5,33:7,35:11,37:13,39:17,41:19,43:21,45:25,48:Dec,50:3,52:5,54:9,56:11,58:15,60:17,62:19,64:23,66:26,68:30,70:2026,72:6,74:8,76:12,78:14,80:16,82:21,84:23,86:27,88:29,90:Feb,92:4,94:6,96:10,98:12,100:17,102:19,104:23,106:25,109:Mar,111:4,113:6,115:10,117:12,119:16,121:18,123:20,125:24,127:26,129:30,131:Apr,133:6,135:8,137:10,139:14,141:16,143:20,145:22,147:24,149:28,152:May,154:5,156:7,158:11,160:13,162:15,164:19,166:21,168:26,170:28,172:Jun,174:3,176:5,178:9,180:11,182:15,184:17,186:22,188:24,190:26,193:Jul,195:6,197:8,199:10,201:14,203:16,205:20,207:22,209:24,211:28,213:30,215:Aug,217:5,219:7,221:11,223:13,225:17,227:19,229:21,231:25,233:27,236:Sep,238:3,240:8,242:10,244:14,246:16,248:18,250:22,252:24,254:28,257:Oct,259:5,261:7,263:9,265:13,267:15,269:19,271:21,273:23,275:27,277:29,279:Nov,281:4,283:6,285:10,287:12,289:16,291:18,293:20,295:24,297:27,299:Dec,301:3,303:7,305:9,307:11,309:15,311:17,313:21,315:23,317:28,319:30,321:2027,323:6,325:8,327:12,329:14,331:19,333:21,335:25,337:27,340:Feb,342:3",
        ),
    ],
};

/// Binance BTCUSDT monthly candles from October 2017: a market with no gaps in its calendar.
const MONTHLY: Fixture = Fixture {
    edge: 8,
    cadence: Cadence::Months,
    first: 1_506_816_000,
    gaps: "0,M110",
    widths: &[
        ("2018", 30.23),
        ("2019", 30.23),
        ("2020", 30.23),
        ("2021", 30.23),
        ("2022", 30.23),
        ("2023", 30.23),
        ("2024", 30.23),
        ("2025", 30.23),
        ("2026", 30.23),
        ("Oct", 20.45),
        ("Nov", 22.27),
        ("Dec", 22.29),
        ("Feb", 21.09),
        ("Mar", 21.68),
        ("Apr", 19.98),
        ("May", 23.39),
        ("Jun", 20.46),
        ("Jul", 16.49),
        ("Aug", 22.11),
        ("Sep", 21.83),
        ("Jan", 18.0),
    ],
    zooms: &[
        (3.0, "3:2018,27:2020,51:2022,75:2024,99:2026"),
        (
            6.0,
            "3:2018,15:2019,27:2020,39:2021,51:2022,63:2023,75:2024,87:2025,99:2026",
        ),
        (
            12.0,
            "3:2018,9:Jul,15:2019,21:Jul,27:2020,33:Jul,39:2021,45:Jul,51:2022,57:Jul,63:2023,69:Jul,75:2024,81:Jul,87:2025,93:Jul,99:2026",
        ),
        (
            20.0,
            "3:2018,9:Jul,15:2019,21:Jul,27:2020,33:Jul,39:2021,45:Jul,51:2022,57:Jul,63:2023,69:Jul,75:2024,81:Jul,87:2025,93:Jul,99:2026",
        ),
        (
            40.0,
            "1:Nov,3:2018,5:Mar,7:May,9:Jul,11:Sep,13:Nov,15:2019,17:Mar,19:May,21:Jul,23:Sep,25:Nov,27:2020,29:Mar,31:May,33:Jul,35:Sep,37:Nov,39:2021,41:Mar,43:May,45:Jul,47:Sep,49:Nov,51:2022,53:Mar,55:May,57:Jul,59:Sep,61:Nov,63:2023,65:Mar,67:May,69:Jul,71:Sep,73:Nov,75:2024,77:Mar,79:May,81:Jul,83:Sep,85:Nov,87:2025,89:Mar,91:May,93:Jul,95:Sep,97:Nov,99:2026,101:Mar",
        ),
    ],
};
