//! Runs every original corpus script through parse/check/lower; indicators also execute one
//! deterministic `OnInit`/`OnCalculate` pass on host bars.

use std::fs;
use std::path::Path;

use degenview_mql::runtime::{Bar, Host};
use degenview_mql::{Interpreter, Limits, ParseOptions, Value, lower, parse};

struct CorpusHost {
    bars: Vec<Bar>,
}

impl Host for CorpusHost {
    fn now_ms(&self) -> i64 {
        1_798_000_000_000
    }
    fn symbol(&self) -> &str {
        "EURUSD"
    }
    fn period(&self) -> i32 {
        16385
    }
    fn digits(&self) -> i32 {
        5
    }
    fn point(&self) -> f64 {
        0.00001
    }
    fn bars(&self, symbol: &str, period: i32) -> Option<&[Bar]> {
        if symbol == "EURUSD" && period == 16385 {
            Some(&self.bars)
        } else {
            None
        }
    }
}

fn bars(count: usize) -> Vec<Bar> {
    (0..count)
        .map(|i| {
            let price = 1.05 + i as f64 * 0.0001;
            Bar {
                time: 1_700_000_000 + i as i64 * 3600,
                open: price,
                high: price + 0.0005,
                low: price - 0.0005,
                close: price + 0.0002,
                tick_volume: 100 + i as i64,
                real_volume: 0,
                spread: 2,
            }
        })
        .collect()
}

#[test]
fn corpus_valid_scripts_run_or_parse_check_lower_cleanly() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/valid");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "mq5"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 4);
    for path in files {
        let source = fs::read_to_string(&path).unwrap();
        let parsed = parse(&source, &ParseOptions::default());
        assert!(
            parsed.diagnostics.is_empty(),
            "{path:?}: {}",
            parsed.render_diagnostics()
        );
        let checked = parsed.check();
        assert!(checked.is_ok(), "{path:?}: {:?}", checked.diagnostics);
        let lowered = lower(checked.program);
        let host = CorpusHost { bars: bars(60) };
        let mut interp = Interpreter::new(lowered, &host, Limits::default());
        if interp.indicator_metadata().on_calculate.is_some() {
            assert_eq!(interp.run_on_init().unwrap(), 0);
            let result = interp.run_on_calculate(0).unwrap();
            assert_eq!(result.return_value, 60);
            assert!(!result.buffers.is_empty());
            if path
                .file_name()
                .is_some_and(|name| name == "indicator_average.mq5")
            {
                let first = result.buffers[0].values[59];
                let second = result.buffers[1].values[59];
                assert!((first - 1.0553).abs() < 1e-9, "{first}");
                assert!((second - 1.05525).abs() < 1e-9, "{second}");
            }
            if path
                .file_name()
                .is_some_and(|name| name == "preprocessor.mq5")
            {
                assert!((result.buffers[0].values[59] - 0.52805).abs() < 1e-9);
                assert!((result.buffers[1].values[59] - 1.0561).abs() < 1e-9);
            }
        } else if interp.lowered_free_function_exists("Exercise") {
            let result = interp.run("Exercise", vec![]);
            assert!(result.is_ok(), "{path:?}: {result:?}");
        } else if interp.lowered_free_function_exists("Classes") {
            let result = interp.run("Classes", vec![]);
            assert!(result.is_ok(), "{path:?}: {result:?}");
        }
        let _ = Value::Void;
    }
}
