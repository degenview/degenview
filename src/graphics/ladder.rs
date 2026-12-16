//! The graphics backends a start may use, in the order they are tried. Data only: `record.rs` decides
//! which one a start takes, from what earlier starts left behind.

use eframe::wgpu::Backends;

/// One way to start the renderer: the wgpu backends the instance may probe.
pub struct Rung {
    pub name: &'static str,
    pub backends: Backends,
    /// The rung to search for a GPU before this one may start on a software renderer. A start can
    /// succeed without one (Windows always offers "Microsoft Basic Render Driver"), so success alone
    /// never says the GPU was found. `None`: this rung takes whatever its backends offer.
    pub gpu_elsewhere: Option<&'static str>,
}

/// Windows: DirectX 12 is on every Windows 10 and later, and the Vulkan driver is the usual place a
/// start dies without a trace (drivers and injected layers that fault while the instance probes it),
/// so it is the last resort, not part of the default.
///
/// DirectX 12 and GL look for a GPU on each other: some GPUs have lost DirectX 12 (Intel's 4th
/// generation graphics, which wgpu hides there) and still drive OpenGL.
#[cfg(windows)]
pub const LADDER: &[Rung] = &[
    Rung {
        name: "dx12",
        backends: Backends::DX12,
        gpu_elsewhere: Some("gl"),
    },
    Rung {
        name: "gl",
        backends: Backends::GL,
        gpu_elsewhere: Some("dx12"),
    },
    Rung {
        name: "vulkan",
        backends: Backends::VULKAN,
        gpu_elsewhere: None,
    },
];

/// macOS has one renderer, Metal.
#[cfg(target_os = "macos")]
pub const LADDER: &[Rung] = &[Rung {
    name: "metal",
    backends: Backends::METAL,
    gpu_elsewhere: None,
}];

/// Elsewhere: Vulkan with GL as its companion, then each alone.
#[cfg(not(any(windows, target_os = "macos")))]
pub const LADDER: &[Rung] = &[
    Rung {
        name: "vulkan+gl",
        backends: Backends::VULKAN.union(Backends::GL),
        gpu_elsewhere: None,
    },
    Rung {
        name: "gl",
        backends: Backends::GL,
        gpu_elsewhere: None,
    },
    Rung {
        name: "vulkan",
        backends: Backends::VULKAN,
        gpu_elsewhere: None,
    },
];

/// `LADDER` with the rung for `preferred` moved to the front, so Settings ▸ Graphics names the
/// first try and the rest stay the fallbacks. A chosen API is taken as it is, software renderer
/// included: it is the way back from a GPU that draws wrongly on the other one. No preference, or
/// one no rung offers, is the ladder as it is. Leaked once per launch: it is chosen once, and the session wants a `'static` slice.
pub fn preferring(preferred: Option<Backends>) -> &'static [Rung] {
    match preferred.and_then(|backends| moved_first(LADDER, backends)) {
        Some(order) => Box::leak(order.into_boxed_slice()),
        None => LADDER,
    }
}

/// `ladder` with the rung that probes `backends` moved to the front; `None` when no rung does.
fn moved_first(ladder: &[Rung], backends: Backends) -> Option<Vec<Rung>> {
    let first = ladder.iter().position(|rung| rung.backends == backends)?;
    let mut order: Vec<Rung> = ladder.iter().map(|rung| Rung { ..*rung }).collect();
    let mut chosen = order.remove(first);
    chosen.gpu_elsewhere = None;
    order.insert(0, chosen);
    Some(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_platform_has_a_rung_and_unique_names() {
        assert!(!LADDER.is_empty());
        for (at, rung) in LADDER.iter().enumerate() {
            assert!(!rung.backends.is_empty(), "{} probes nothing", rung.name);
            assert!(LADDER[..at].iter().all(|other| other.name != rung.name));
            if let Some(partner) = rung.gpu_elsewhere {
                assert_ne!(partner, rung.name);
                assert!(LADDER.iter().any(|other| other.name == partner));
            }
        }
    }

    #[test]
    fn a_preferred_backend_goes_first_and_the_others_stay_in_order() {
        for rung in LADDER {
            let order = preferring(Some(rung.backends));
            assert_eq!(order.len(), LADDER.len());
            assert_eq!(order[0].name, rung.name);
            let rest: Vec<_> = order[1..].iter().map(|other| other.name).collect();
            let expected: Vec<_> = LADDER
                .iter()
                .filter(|other| other.name != rung.name)
                .map(|other| other.name)
                .collect();
            assert_eq!(rest, expected);
        }
    }

    #[test]
    fn no_preference_or_an_unknown_one_keeps_the_ladder() {
        assert_eq!(preferring(None).len(), LADDER.len());
        assert_eq!(preferring(None)[0].name, LADDER[0].name);
        assert_eq!(
            preferring(Some(Backends::BROWSER_WEBGPU))[0].name,
            LADDER[0].name
        );
    }

    #[test]
    fn a_chosen_api_keeps_its_software_renderer_while_the_others_still_look_for_a_gpu() {
        let rung = |name, backends, gpu_elsewhere| Rung {
            name,
            backends,
            gpu_elsewhere,
        };
        let ladder = [
            rung("dx12", Backends::DX12, Some("gl")),
            rung("gl", Backends::GL, Some("dx12")),
        ];
        let order = moved_first(&ladder, Backends::DX12).expect("a rung probes DirectX 12");
        assert_eq!(order[0].gpu_elsewhere, None);
        assert_eq!(order[1].gpu_elsewhere, Some("dx12"));
    }

    /// The point of making Settings' choice a rung: when it does not start, the next start (and
    /// this one) takes the platform's own order, and the choice is not tried again on this build.
    #[test]
    fn a_preferred_backend_that_does_not_start_is_skipped_like_any_rung() {
        use super::super::record::{Record, Search};
        let ladder = [
            Rung {
                name: "dx12",
                backends: Backends::DX12,
                gpu_elsewhere: None,
            },
            Rung {
                name: "gl",
                backends: Backends::GL,
                gpu_elsewhere: None,
            },
            Rung {
                name: "vulkan",
                backends: Backends::VULKAN,
                gpu_elsewhere: None,
            },
        ];
        let order = moved_first(&ladder, Backends::VULKAN).expect("a rung probes Vulkan");
        let mut record = Record::default();
        let first = record.select(&order, "launch-1", &Search::default());
        assert_eq!(first.rung.name, "vulkan", "the choice goes first");
        let attempt = first.attempt.clone();
        record.fail(&attempt);
        let second = record.select(&order, "launch-1", &Search::default());
        assert_eq!(second.rung.name, "dx12", "then the platform's own order");
        // A launch that died in the driver leaves its mark: the next one skips it as well.
        let mut next = Record::open(record.clone(), "");
        let third = next.select(&order, "launch-2", &Search::default());
        assert_ne!(third.rung.name, "vulkan");
    }
}
