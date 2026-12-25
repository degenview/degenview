//! The language-neutral profile report the Studio's profiler, drawer and editor draw.

use degenview_pine::syntax::token::Diagnostic;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegionKind {
    Statement,
    Loop,
    Branch,
    Function,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub kind: RegionKind,
    pub offset: usize,
    pub start: Position,
    pub end: Position,
    pub parent: Option<u32>,
    pub blocks: Vec<Option<u32>>,
    pub name: Option<String>,
    pub has_children: bool,
}

impl Region {
    pub fn spans_lines(&self) -> bool {
        self.end.line > self.start.line
    }

    pub fn is_block(&self) -> bool {
        self.has_children || (self.kind != RegionKind::Statement && self.spans_lines())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionTable {
    regions: Vec<Region>,
    by_offset: Vec<(usize, u32)>,
}

impl RegionTable {
    pub fn from_parts(regions: Vec<Region>, mut by_offset: Vec<(usize, u32)>) -> Self {
        by_offset.sort_unstable();
        by_offset.dedup_by_key(|(offset, _)| *offset);
        Self { regions, by_offset }
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    pub fn get(&self, index: u32) -> Option<&Region> {
        self.regions.get(index as usize)
    }

    pub fn enclosing(&self, offset: usize) -> Option<u32> {
        let before = self
            .by_offset
            .partition_point(|(start, _)| *start <= offset);
        self.by_offset
            .get(..before)?
            .iter()
            .rev()
            .map(|(_, index)| *index)
            .find(|index| {
                self.regions
                    .get(*index as usize)
                    .is_some_and(|region| region.end.offset >= offset)
            })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RegionStats {
    pub executions: u64,
    pub inclusive_ns: u64,
    pub exclusive_ns: u64,
    pub slowest_ns: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CallSiteStats {
    pub offset: usize,
    pub function: u32,
    pub calls: u64,
    pub inclusive_ns: u64,
    pub exclusive_ns: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Interruption {
    Cancelled,
    TimedOut,
    Failed(Diagnostic),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Completeness {
    Complete,
    Partial(Interruption),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Summary {
    pub bars: u64,
    pub realtime_bars: u64,
    pub total_ns: u64,
    pub cut_bar: bool,
    pub attributed_ns: u64,
    pub measured_executions: u64,
    pub overhead_ns: u64,
    pub waited_ns: u64,
    pub pair_cost_ns: u64,
    pub call_pair_cost_ns: u64,
    pub resolution_ns: u64,
}

impl Summary {
    pub fn unattributed_ns(&self) -> u64 {
        self.total_ns.saturating_sub(self.attributed_ns)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineStats {
    pub line: usize,
    pub time_ns: u64,
    pub line_time_ns: u64,
    pub executions: u64,
    pub slowest_ns: u64,
    pub region: u32,
    pub kind: RegionKind,
    pub block: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileReport {
    pub table: std::sync::Arc<RegionTable>,
    pub stats: Vec<RegionStats>,
    pub call_sites: Vec<CallSiteStats>,
    pub summary: Summary,
    pub completeness: Completeness,
    /// Whether the run can be stopped part-way through a bar (Pine), as opposed to one call over
    /// the whole series (MQL5, where `summary.bars` is the series length and no bar is "current").
    pub per_bar: bool,
}

impl ProfileReport {
    pub fn is_complete(&self) -> bool {
        self.completeness == Completeness::Complete
    }

    pub fn stats_of(&self, region: u32) -> RegionStats {
        self.stats.get(region as usize).copied().unwrap_or_default()
    }

    pub fn share(&self, ns: u64) -> f64 {
        if self.summary.total_ns == 0 {
            0.0
        } else {
            ns as f64 / self.summary.total_ns as f64
        }
    }

    pub fn iterations(&self, region: u32) -> Option<u64> {
        let region = self.table.get(region)?;
        if region.kind != RegionKind::Loop {
            return None;
        }
        let first = (*region.blocks.first()?)?;
        Some(self.stats_of(first).executions)
    }

    pub fn branch_executions(&self, region: u32) -> Vec<Option<u64>> {
        let Some(region) = self.table.get(region) else {
            return Vec::new();
        };
        if region.kind != RegionKind::Branch {
            return Vec::new();
        }
        region
            .blocks
            .iter()
            .map(|first| first.map(|first| self.stats_of(first).executions))
            .collect()
    }

    pub fn lines(&self) -> Vec<LineStats> {
        let regions = self.table.regions();
        let mut lines: Vec<LineStats> = Vec::new();
        let mut order: Vec<usize> = (0..regions.len()).collect();
        order.sort_by_key(|index| regions[*index].start.line);
        for index in order {
            let Some(region) = regions.get(index) else {
                continue;
            };
            let stats = self.stats.get(index).copied().unwrap_or_default();
            if stats.executions == 0 {
                continue;
            }
            let line = region.start.line;
            let covered = region
                .parent
                .and_then(|parent| regions.get(parent as usize))
                .is_some_and(|parent| parent.start.line == line);
            match lines.last_mut().filter(|last| last.line == line) {
                Some(last) => {
                    last.line_time_ns += stats.exclusive_ns;
                    if !covered {
                        last.time_ns += stats.inclusive_ns;
                        last.executions += stats.executions;
                        last.slowest_ns = last.slowest_ns.max(stats.slowest_ns);
                        if last.block.is_none() && region.is_block() {
                            last.block = Some((region.start.line, region.end.line));
                        }
                    }
                }
                None => lines.push(LineStats {
                    line,
                    time_ns: stats.inclusive_ns,
                    line_time_ns: stats.exclusive_ns,
                    executions: stats.executions,
                    slowest_ns: stats.slowest_ns,
                    region: index as u32,
                    kind: region.kind,
                    block: region
                        .is_block()
                        .then_some((region.start.line, region.end.line)),
                }),
            }
        }
        lines
    }

    pub fn hottest_lines(&self, limit: usize) -> Vec<LineStats> {
        let mut lines: Vec<LineStats> = self
            .lines()
            .into_iter()
            .filter(|line| line.line_time_ns > 0)
            .collect();
        lines.sort_by(|a, b| {
            b.line_time_ns
                .cmp(&a.line_time_ns)
                .then(a.line.cmp(&b.line))
        });
        lines.truncate(limit);
        lines
    }

    pub fn hottest_function(&self) -> Option<(u32, RegionStats)> {
        self.table
            .regions()
            .iter()
            .enumerate()
            .filter(|(_, region)| region.kind == RegionKind::Function)
            .map(|(index, _)| (index as u32, self.stats_of(index as u32)))
            .filter(|(_, stats)| stats.executions > 0)
            .max_by_key(|(index, stats)| (stats.inclusive_ns, std::cmp::Reverse(*index)))
    }

    pub fn hottest_block(&self) -> Option<(u32, RegionStats)> {
        self.table
            .regions()
            .iter()
            .enumerate()
            .filter(|(_, region)| region.is_block())
            .map(|(index, _)| (index as u32, self.stats_of(index as u32)))
            .filter(|(_, stats)| stats.executions > 0)
            .max_by_key(|(index, stats)| (stats.inclusive_ns, std::cmp::Reverse(*index)))
    }

    pub fn call_sites_of(&self, function: u32) -> Vec<CallSiteStats> {
        let mut sites: Vec<CallSiteStats> = self
            .call_sites
            .iter()
            .filter(|site| site.function == function)
            .copied()
            .collect();
        sites.sort_by_key(|site| std::cmp::Reverse(site.inclusive_ns));
        sites
    }
}

// MARK: Conversions from the engines

fn pine_kind(kind: degenview_pine::profile::RegionKind) -> RegionKind {
    match kind {
        degenview_pine::profile::RegionKind::Statement => RegionKind::Statement,
        degenview_pine::profile::RegionKind::Loop => RegionKind::Loop,
        degenview_pine::profile::RegionKind::Branch => RegionKind::Branch,
        degenview_pine::profile::RegionKind::Function => RegionKind::Function,
    }
}

fn mql_kind(kind: degenview_mql::profile::RegionKind) -> RegionKind {
    match kind {
        degenview_mql::profile::RegionKind::Statement => RegionKind::Statement,
        degenview_mql::profile::RegionKind::Loop => RegionKind::Loop,
        degenview_mql::profile::RegionKind::Branch => RegionKind::Branch,
        degenview_mql::profile::RegionKind::Function => RegionKind::Function,
    }
}

/// Converts a Pine profile's figures into the neutral report.
pub fn from_pine_report(report: &degenview_pine::profile::ProfileReport) -> ProfileReport {
    let table = &report.table;
    let mut regions = Vec::with_capacity(table.regions().len());
    let mut by_offset = Vec::with_capacity(table.regions().len());
    for (index, region) in table.regions().iter().enumerate() {
        let start = Position {
            line: region.start.line,
            column: region.start.column,
            offset: region.start.offset,
        };
        let end = Position {
            line: region.end.line,
            column: region.end.column,
            offset: region.end.offset,
        };
        by_offset.push((region.offset, index as u32));
        regions.push(Region {
            kind: pine_kind(region.kind),
            offset: region.offset,
            start,
            end,
            parent: region.parent,
            blocks: region.blocks.clone(),
            name: region.name.clone(),
            has_children: region.has_children,
        });
    }
    let stats = report
        .stats
        .iter()
        .map(|stats| RegionStats {
            executions: stats.executions,
            inclusive_ns: stats.inclusive_ns,
            exclusive_ns: stats.exclusive_ns,
            slowest_ns: stats.slowest_ns,
        })
        .collect();
    let call_sites = report
        .call_sites
        .iter()
        .map(|site| CallSiteStats {
            offset: site.offset,
            function: site.function,
            calls: site.calls,
            inclusive_ns: site.inclusive_ns,
            exclusive_ns: site.exclusive_ns,
        })
        .collect();
    let s = &report.summary;
    let completeness = match &report.completeness {
        degenview_pine::profile::Completeness::Complete => Completeness::Complete,
        degenview_pine::profile::Completeness::Partial(why) => Completeness::Partial(match why {
            degenview_pine::profile::Interruption::Cancelled => Interruption::Cancelled,
            degenview_pine::profile::Interruption::TimedOut => Interruption::TimedOut,
            degenview_pine::profile::Interruption::Failed(error) => {
                Interruption::Failed(error.clone())
            }
        }),
    };
    ProfileReport {
        table: std::sync::Arc::new(RegionTable::from_parts(regions, by_offset)),
        stats,
        call_sites,
        summary: Summary {
            bars: s.bars,
            realtime_bars: s.realtime_bars,
            total_ns: s.total_ns,
            cut_bar: s.cut_bar,
            attributed_ns: s.attributed_ns,
            measured_executions: s.measured_executions,
            overhead_ns: s.overhead_ns,
            waited_ns: s.waited_ns,
            pair_cost_ns: s.pair_cost_ns,
            call_pair_cost_ns: s.call_pair_cost_ns,
            resolution_ns: s.resolution_ns,
        },
        completeness,
        per_bar: true,
    }
}

/// Converts an MQL5 profile's figures into the neutral report.
pub fn from_mql_report(
    report: &degenview_mql::profile::ProfileReport,
    source_map: &degenview_mql::SourceMap,
    source: &str,
) -> ProfileReport {
    let table = &report.table;
    let mut regions = Vec::with_capacity(table.regions().len());
    let mut by_offset = Vec::with_capacity(table.regions().len());
    for (index, region) in table.regions().iter().enumerate() {
        let start = Position {
            line: region.start.line,
            column: region.start.column,
            offset: region.start.offset,
        };
        let end = Position {
            line: region.end.line,
            column: region.end.column,
            offset: region.end.offset,
        };
        by_offset.push((region.offset, index as u32));
        regions.push(Region {
            kind: mql_kind(region.kind),
            offset: region.offset,
            start,
            end,
            parent: region.parent,
            blocks: region.blocks.clone(),
            name: region.name.clone(),
            has_children: region.has_children,
        });
    }
    let stats = report
        .stats
        .iter()
        .map(|stats| RegionStats {
            executions: stats.executions,
            inclusive_ns: stats.inclusive_ns,
            exclusive_ns: stats.exclusive_ns,
            slowest_ns: stats.slowest_ns,
        })
        .collect();
    let call_sites = report
        .call_sites
        .iter()
        .map(|site| CallSiteStats {
            offset: site.offset,
            function: site.function,
            calls: site.calls,
            inclusive_ns: site.inclusive_ns,
            exclusive_ns: site.exclusive_ns,
        })
        .collect();
    let s = &report.summary;
    let completeness = match &report.completeness {
        degenview_mql::profile::Completeness::Complete => Completeness::Complete,
        degenview_mql::profile::Completeness::Partial(why) => Completeness::Partial(match why {
            degenview_mql::profile::Interruption::Cancelled => Interruption::Cancelled,
            degenview_mql::profile::Interruption::TimedOut => Interruption::TimedOut,
            degenview_mql::profile::Interruption::Failed(error) => Interruption::Failed(
                crate::host::mql::compile::map_diagnostic(error, source_map, source),
            ),
        }),
    };
    ProfileReport {
        table: std::sync::Arc::new(RegionTable::from_parts(regions, by_offset)),
        stats,
        call_sites,
        summary: Summary {
            bars: s.bars,
            realtime_bars: s.realtime_bars,
            total_ns: s.total_ns,
            cut_bar: s.cut_bar,
            attributed_ns: s.attributed_ns,
            measured_executions: s.measured_executions,
            overhead_ns: s.overhead_ns,
            waited_ns: s.waited_ns,
            pair_cost_ns: s.pair_cost_ns,
            call_pair_cost_ns: s.call_pair_cost_ns,
            resolution_ns: s.resolution_ns,
        },
        completeness,
        per_bar: false,
    }
}
