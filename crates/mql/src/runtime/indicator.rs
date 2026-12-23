//! Indicator runtime state: buffer bindings, mutable plot/indicator properties and call results.

use super::value::LValue;
use std::collections::HashMap;

use crate::indicator::IndicatorMetadata;

#[derive(Clone, Debug)]
pub struct BufferBinding {
    pub kind: i32,
    pub lvalue: LValue,
}

#[derive(Clone, Debug)]
pub struct IndicatorHandle {
    pub id: i64,
    pub symbol: String,
    pub period: i32,
    pub buffers: Vec<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct IndicatorState {
    pub metadata: IndicatorMetadata,
    pub buffers: Vec<Option<BufferBinding>>,
    pub uninit_reason: i64,
    pub applied_to: i64,
    pub timer_ms: Option<i64>,
    pub timer_millisecond: bool,
    pub handles: HashMap<i64, IndicatorHandle>,
    pub next_handle: i64,
    pub custom_events: Vec<(i64, i64, f64, String)>,
}

impl IndicatorState {
    pub fn new(metadata: IndicatorMetadata) -> Self {
        let count = metadata.buffer_count;
        Self {
            metadata,
            buffers: vec![None; count],
            uninit_reason: 0,
            applied_to: 0,
            timer_ms: None,
            timer_millisecond: false,
            handles: HashMap::new(),
            next_handle: 10,
            custom_events: Vec::new(),
        }
    }

    pub fn ensure_buffer_slot(&mut self, index: usize) {
        if self.buffers.len() <= index {
            self.buffers.resize(index + 1, None);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IndicatorBuffer {
    pub index: usize,
    pub kind: i32,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct IndicatorResult {
    pub return_value: i64,
    pub buffers: Vec<IndicatorBuffer>,
    pub metadata: IndicatorMetadata,
}
