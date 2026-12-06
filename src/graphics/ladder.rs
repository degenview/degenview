//! The graphics backends a start may use, in the order they are tried. Data only: `record.rs` decides
//! which one a start takes, from what earlier starts left behind.

use eframe::wgpu::Backends;

/// One way to start the renderer: the wgpu backends the instance may probe.
pub struct Rung {
    pub name: &'static str,
    pub backends: Backends,
}

/// Windows: DirectX 12 is on every Windows 10 and later, and the Vulkan driver is the usual place a
/// start dies without a trace (drivers and injected layers that fault while the instance probes it),
/// so it is the last resort, not part of the default.
#[cfg(windows)]
pub const LADDER: &[Rung] = &[
    Rung {
        name: "dx12",
        backends: Backends::DX12,
    },
    Rung {
        name: "gl",
        backends: Backends::GL,
    },
    Rung {
        name: "vulkan",
        backends: Backends::VULKAN,
    },
];

/// macOS has one renderer, Metal.
#[cfg(target_os = "macos")]
pub const LADDER: &[Rung] = &[Rung {
    name: "metal",
    backends: Backends::METAL,
}];

/// Elsewhere: Vulkan with GL as its companion, then each alone.
#[cfg(not(any(windows, target_os = "macos")))]
pub const LADDER: &[Rung] = &[
    Rung {
        name: "vulkan+gl",
        backends: Backends::VULKAN.union(Backends::GL),
    },
    Rung {
        name: "gl",
        backends: Backends::GL,
    },
    Rung {
        name: "vulkan",
        backends: Backends::VULKAN,
    },
];

/// `LADDER` with the rung for `preferred` moved to the front, so Settings ▸ Graphics names the
/// first try and the rest stay the fallbacks. No preference, or one no rung offers, is the ladder as
/// it is. Leaked once per launch: it is chosen once, and the session wants a `'static` slice.
pub fn preferring(preferred: Option<Backends>) -> &'static [Rung] {
    let Some(first) =
        preferred.and_then(|backends| LADDER.iter().position(|rung| rung.backends == backends))
    else {
        return LADDER;
    };
    let mut order: Vec<Rung> = LADDER
        .iter()
        .map(|rung| Rung {
            name: rung.name,
            backends: rung.backends,
        })
        .collect();
    let chosen = order.remove(first);
    order.insert(0, chosen);
    Box::leak(order.into_boxed_slice())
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
}
