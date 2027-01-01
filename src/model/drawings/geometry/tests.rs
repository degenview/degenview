use super::*;
use crate::model::drawings::Drawing;
use crate::model::drawings::style::DrawingStyle;

fn anchor(time_ms: i64, price: f64) -> Anchor {
    Anchor { time_ms, price }
}

#[test]
fn a_position_is_a_box_whose_target_and_stop_share_its_right_edge() {
    use crate::model::forecast::position::Side;
    let entry = anchor(1_000, 100.0);
    let long = Geometry::from_anchors(
        Tool::LongPosition,
        &[entry, anchor(9_000, 110.0), anchor(4_000, 95.0)],
    )
    .unwrap();
    // The stop is under the target whatever time the third click was at.
    assert_eq!(
        long.anchors(),
        [entry, anchor(9_000, 110.0), anchor(9_000, 95.0)]
    );
    assert_eq!(long.tool(), Tool::LongPosition);
    let short = Geometry::from_anchors(
        Tool::ShortPosition,
        &[entry, anchor(9_000, 90.0), anchor(9_000, 105.0)],
    )
    .unwrap();
    assert!(matches!(
        short,
        Geometry::Position {
            side: Side::Short,
            ..
        }
    ));
    assert_eq!(short.tool(), Tool::ShortPosition);
    // Dragging the stop sideways changes nothing about when it is: only its price is its own.
    let mut dragged = long.clone();
    dragged.anchors_mut()[2].time_ms = 1;
    dragged.anchors_mut()[2].price = 92.0;
    dragged.constrain(&long);
    assert_eq!(dragged.anchors()[2], anchor(9_000, 92.0));
    assert_eq!(dragged.reads(2), (false, true));
    assert_eq!(dragged.reads(1), (true, true));
    // Dragging the target sideways takes the stop with it.
    let mut wider = long.clone();
    wider.anchors_mut()[1].time_ms = 20_000;
    wider.constrain(&long);
    assert_eq!(wider.anchors()[2].time_ms, 20_000);
    // Every anchor must be a number.
    assert!(
        Geometry::from_anchors(
            Tool::LongPosition,
            &[entry, anchor(9_000, f64::NAN), anchor(9_000, 95.0)]
        )
        .is_none()
    );
}

#[test]
fn a_time_cycles_end_follows_its_start_in_price() {
    let (start, end) = (anchor(1_000, 100.0), anchor(5_000, 108.0));
    let cycle = Geometry::from_anchors(Tool::TimeCycles, &[start, end]).unwrap();
    // Built on one baseline, and its end is read for its time only.
    assert_eq!(cycle.anchors()[1], anchor(5_000, 100.0));
    assert_eq!(cycle.reads(0), (true, true));
    assert_eq!(cycle.reads(1), (true, false));
    // Dragging the end up or down changes only when it is.
    let mut dragged = cycle.clone();
    dragged.anchors_mut()[1].price = 140.0;
    dragged.anchors_mut()[1].time_ms = 7_000;
    dragged.constrain(&cycle);
    assert_eq!(dragged.anchors()[1], anchor(7_000, 100.0));
    // Dragging the start moves the baseline, and the end with it.
    let mut lifted = cycle.clone();
    lifted.anchors_mut()[0].price = 90.0;
    lifted.constrain(&cycle);
    assert_eq!(lifted.anchors()[1].price, 90.0);
    // The other cycles keep both prices: a sine's extremes are two heights.
    let sine = Geometry::from_anchors(Tool::SineLine, &[start, end]).unwrap();
    assert_eq!(sine.anchors()[1], end);
    assert_eq!(sine.reads(1), (true, true));
}

#[test]
fn a_position_from_its_entry_alone_has_a_target_a_stop_and_a_width() {
    use crate::model::forecast::position::Side;
    let entry = anchor(0, 100.0);
    for (tool, side) in [
        (Tool::LongPosition, Side::Long),
        (Tool::ShortPosition, Side::Short),
    ] {
        let geometry = Geometry::from_anchors(tool, &[entry]).unwrap();
        let [entry, target, stop] = geometry.anchors()[..] else {
            panic!("three anchors");
        };
        // The profit is on the winning side and the stop on the losing one, with twice the
        // reward as risk.
        assert!(side.sign() * (target.price - entry.price) > 0.0, "{tool:?}");
        assert!(side.sign() * (entry.price - stop.price) > 0.0, "{tool:?}");
        let reward = (target.price - entry.price).abs();
        let risk = (entry.price - stop.price).abs();
        assert!((reward / risk - 2.0).abs() < 1e-9);
        assert!(target.time_ms > entry.time_ms);
        assert_eq!(target.time_ms, stop.time_ms);
    }
    // Even a price of nothing makes a position that can be drawn.
    let free = Geometry::from_anchors(Tool::LongPosition, &[anchor(0, 0.0)]).unwrap();
    assert!(free.is_valid());
}

#[test]
fn the_range_tools_read_what_they_measure() {
    let (a, b) = (anchor(0, 1.0), anchor(60_000, 2.0));
    let price = Geometry::from_anchors(Tool::PriceRange, &[a, b]).unwrap();
    let date = Geometry::from_anchors(Tool::DateRange, &[a, b]).unwrap();
    let both = Geometry::from_anchors(Tool::DateAndPriceRange, &[a, b]).unwrap();
    assert_eq!(price.tool(), Tool::PriceRange);
    assert_eq!(date.tool(), Tool::DateRange);
    assert_eq!(both.tool(), Tool::DateAndPriceRange);
    // A date range has no price to edit.
    assert_eq!(
        (date.reads(0), date.reads(1)),
        ((true, false), (true, false))
    );
    assert_eq!(price.reads(0), (true, true));
    assert_eq!(both.reads(1), (true, true));
    // Two anchors on one point measure nothing.
    assert!(Geometry::from_anchors(Tool::PriceRange, &[a, a]).is_none());
}

#[test]
fn the_volume_tools_read_the_bar_and_need_a_range_where_they_have_one() {
    let (a, b) = (anchor(0, 1.0), anchor(60_000, 2.0));
    let vwap = Geometry::from_anchors(Tool::AnchoredVwap, &[a]).unwrap();
    let anchored = Geometry::from_anchors(Tool::AnchoredVolumeProfile, &[a]).unwrap();
    let fixed = Geometry::from_anchors(Tool::FixedRangeVolumeProfile, &[a, b]).unwrap();
    for geometry in [&vwap, &anchored, &fixed] {
        assert_eq!(geometry.reads(0), (true, false));
    }
    assert_eq!(fixed.reads(1), (true, false));
    // A range of one moment is no range, however far apart its prices are.
    assert!(Geometry::from_anchors(Tool::FixedRangeVolumeProfile, &[a, anchor(0, 9.0)]).is_none());
    assert!(Geometry::from_anchors(Tool::AnchoredVwap, &[a, b]).is_none());
}

#[test]
fn a_ghost_feed_always_starts_with_the_same_seed_for_the_same_start() {
    let (a, b) = (anchor(5, 1.0), anchor(60_000, 2.0));
    let first = Geometry::from_anchors(Tool::GhostFeed, &[a, b]).unwrap();
    let again = Geometry::from_anchors(Tool::GhostFeed, &[a, anchor(120_000, 3.0)]).unwrap();
    let other = Geometry::from_anchors(Tool::GhostFeed, &[anchor(6, 1.0), b]).unwrap();
    let seed = |geometry: &Geometry| match geometry {
        Geometry::Ghost { seed, .. } => *seed,
        _ => panic!("a ghost feed"),
    };
    assert_eq!(
        seed(&first),
        seed(&again),
        "the end does not change the run's seed"
    );
    assert_ne!(seed(&first), seed(&other));
    assert_eq!(Geometry::ghost_seed(a), seed(&first));
    // A preview and the finished drawing agree.
    assert_eq!(Geometry::preview(Tool::GhostFeed, &[a, b]), Some(first));
}

#[test]
fn a_sector_needs_a_radius_and_a_bars_pattern_needs_the_chart() {
    let (c, r, t) = (anchor(0, 1.0), anchor(60_000, 1.0), anchor(60_000, 3.0));
    assert!(Geometry::from_anchors(Tool::Sector, &[c, r, t]).is_some());
    assert!(Geometry::from_anchors(Tool::Sector, &[c, c, t]).is_none());
    // Copying bars needs bars: three clicks alone cannot make one, nor preview one.
    assert!(Geometry::from_anchors(Tool::BarsPattern, &[c, r, t]).is_none());
    assert!(Geometry::preview(Tool::BarsPattern, &[c, r]).is_none());
    // The one a person made (the sample a test uses) is valid and has its one anchor.
    let sample = Drawing::sample(Tool::BarsPattern, 1, &[c, r, t], DrawingStyle::default())
        .expect("a pattern");
    assert_eq!(sample.anchors(), [t]);
    assert_eq!(sample.tool(), Some(Tool::BarsPattern));
}

#[test]
fn a_disjoint_channel_starts_as_long_as_its_first_edge() {
    let (a, b, c) = (anchor(0, 10.0), anchor(60_000, 14.0), anchor(90_000, 20.0));
    let Some(Geometry::DisjointChannel { d, .. }) =
        Geometry::from_anchors(Tool::DisjointChannel, &[a, b, c])
    else {
        panic!("disjoint");
    };
    assert_eq!(d.time_ms, 150_000, "ends one edge-length after it starts");
    // The preview of the same three clicks is the same shape.
    assert_eq!(
        Geometry::preview(Tool::DisjointChannel, &[a, b, c]),
        Geometry::from_anchors(Tool::DisjointChannel, &[a, b, c])
    );
}

#[test]
fn pitchfork_tools_map_to_their_variants_and_back() {
    for variant in PitchforkVariant::ALL {
        assert_eq!(PitchforkVariant::of_tool(variant.tool()), Some(variant));
    }
    assert_eq!(PitchforkVariant::of_tool(Tool::Rectangle), None);
    let anchors = [anchor(0, 1.0), anchor(10, 5.0), anchor(20, 2.0)];
    for variant in PitchforkVariant::ALL {
        let drawing = Drawing::build(variant.tool(), 1, &anchors, DrawingStyle::default()).unwrap();
        assert_eq!(drawing.tool(), Some(variant.tool()));
        let Some(Geometry::Pitchfork { variant: made, .. }) = drawing.geometry() else {
            panic!("pitchfork");
        };
        assert_eq!(*made, variant);
    }
}

#[test]
fn editing_keeps_each_tool_what_it_is() {
    let at = anchor(5_000, 10.0);
    let moved = anchor(9_000, 12.0);
    let mut horizontal = Geometry::HorizontalLine { at: moved };
    horizontal.constrain(&Geometry::HorizontalLine { at });
    assert_eq!(
        horizontal,
        Geometry::HorizontalLine {
            at: anchor(5_000, 12.0)
        },
        "a level line slides along its price only"
    );
    let mut vertical = Geometry::VerticalLine { at: moved };
    vertical.constrain(&Geometry::VerticalLine { at });
    assert_eq!(
        vertical,
        Geometry::VerticalLine {
            at: anchor(9_000, 10.0)
        }
    );
    // A horizontal ray's origin moves freely, and a crossline's point too.
    let mut ray = Geometry::HorizontalRay { at: moved };
    ray.constrain(&Geometry::HorizontalRay { at });
    assert_eq!(ray, Geometry::HorizontalRay { at: moved });
    // A flat channel keeps its level edge in the middle of its sloped one.
    let mut flat = Geometry::FlatChannel {
        a: anchor(0, 1.0),
        b: anchor(100, 3.0),
        c: anchor(7, 2.0),
    };
    flat.constrain(&flat.clone());
    assert_eq!(
        flat.anchors()[2],
        anchor(50, 2.0),
        "only the price of the level edge is its own"
    );
    // What each anchor reads.
    assert_eq!(horizontal.reads(0), (false, true));
    assert_eq!(vertical.reads(0), (true, false));
    assert_eq!(flat.reads(2), (false, true));
    assert_eq!(flat.reads(0), (true, true));
    let regression = Geometry::Regression {
        a: anchor(0, 1.0),
        b: anchor(9, 1.0),
    };
    assert_eq!(
        (regression.reads(0), regression.reads(1)),
        ((true, false), (true, false))
    );
}

#[test]
fn a_preview_is_always_a_recognisable_shape() {
    let a = anchor(0, 1.0);
    let b = anchor(30, 4.0);
    // One anchor placed plus the pointer: every tool previews, even degenerate.
    for tool in Tool::GROUPED.into_iter().filter(|tool| {
        !matches!(
            tool,
            Tool::Brush | Tool::Image | Tool::Post | Tool::BarsPattern
        )
    }) {
        assert!(Geometry::preview(tool, &[a]).is_some(), "{tool:?}");
        assert!(Geometry::preview(tool, &[a, b]).is_some(), "{tool:?}");
    }
    assert!(Geometry::preview(Tool::Rectangle, &[]).is_none());
    assert!(Geometry::preview(Tool::Cursor, &[a, b]).is_none());
    // A curve is straight until its control is placed, then bends to the pointer.
    let Some(Geometry::Curve { control, .. }) = Geometry::preview(Tool::Curve, &[a, b]) else {
        panic!("curve");
    };
    assert_eq!(control, anchor(15, 2.5));
    let bent = anchor(15, 9.0);
    let Some(Geometry::Curve {
        a: ca,
        b: cb,
        control,
    }) = Geometry::preview(Tool::Curve, &[a, b, bent])
    else {
        panic!("curve");
    };
    assert_eq!((ca, cb, control), (a, b, bent));
    // A double curve places its controls one after the other.
    let Some(Geometry::DoubleCurve { c1, c2, .. }) =
        Geometry::preview(Tool::DoubleCurve, &[a, b, bent])
    else {
        panic!("double curve");
    };
    assert_eq!((c1, c2), (bent, bent));
    // The full set of anchors previews the same shape it commits.
    let c = anchor(10, 7.0);
    let d = anchor(20, 0.0);
    assert_eq!(
        Geometry::preview(Tool::DoubleCurve, &[a, b, c, d]),
        Geometry::from_anchors(Tool::DoubleCurve, &[a, b, c, d])
    );
    assert_eq!(
        Geometry::preview(Tool::Triangle, &[a, b, c]),
        Geometry::from_anchors(Tool::Triangle, &[a, b, c])
    );
    assert!(Geometry::preview(Tool::Rectangle, &[a, anchor(1, f64::NAN)]).is_none());
}

#[test]
fn anchors_can_be_replaced_one_by_one() {
    let mut geometry = Geometry::from_anchors(
        Tool::DoubleCurve,
        &[
            anchor(0, 1.0),
            anchor(10, 2.0),
            anchor(3, 5.0),
            anchor(7, 5.0),
        ],
    )
    .unwrap();
    *geometry.anchors_mut()[3] = anchor(8, 9.0);
    assert_eq!(geometry.anchors()[3], anchor(8, 9.0));
    assert_eq!(geometry.anchors().len(), 4);
    assert_eq!(geometry.anchors_mut().len(), 4);
}
