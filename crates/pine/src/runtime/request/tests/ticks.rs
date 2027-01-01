//! What a request leaves alone on the chart while a live bar ticks.

use super::*;

/// The messages of the alerts the session emitted for each tick.
fn alerts_after_each_tick(source: &str) -> Vec<Vec<String>> {
    after_each_tick(source, |session| {
        session
            .emitted_alerts
            .iter()
            .map(|alert| alert.message.clone())
            .collect()
    })
}

#[test]
fn a_request_does_not_touch_the_charts_varip_state() {
    let counter = "varip n = 0\nn += 1\nplot(n)\n";
    let alone = plotted_after_each_tick(counter);
    assert_eq!(alone, [Some(1.0), Some(2.0)]);
    // The same counter, read by a request whose result nothing uses.
    let requested = plotted_after_each_tick(&format!(
        "{counter}ignored = request.security(\"ETHUSDT\", \"1\", n)"
    ));
    assert_eq!(requested, alone);
}

#[test]
fn an_alert_in_a_slice_does_not_fire_from_the_requested_series() {
    let request = "ignored = request.security(\"ETHUSDT\", \"1\", level)";
    // The slice replays the whole `if`, alert included; only the chart's own run fires it.
    assert_eq!(
        alerts_after_each_tick(&format!(
            "level = 0.0\nif close > 0\n    level := close\n    alert(\"hi\", alert.freq_all)\n{request}"
        )),
        [["hi"], ["hi"]]
    );
    assert_eq!(
        alerts_after_each_tick(&format!(
            "level = 0.0\nnotify() =>\n    alert(\"hi\", alert.freq_all)\n    close\nif close > 0\n    level := notify()\n{request}"
        )),
        [["hi"], ["hi"]],
        "through a function the slice calls"
    );
}

#[test]
fn a_request_does_not_use_up_the_once_per_bar_alert() {
    // The request runs `notify` first: on ETHUSDT (closes above 50) the message would read `true`
    // and the chart's own call would find the bar's alert already given.
    assert_eq!(
        alerts_after_each_tick(
            "notify() =>\n    alert(str.tostring(close > 50), alert.freq_once_per_bar)\n    close\nignored = request.security(\"ETHUSDT\", \"1\", notify())\nplot(notify())"
        ),
        [vec!["false"], vec![]]
    );
}
