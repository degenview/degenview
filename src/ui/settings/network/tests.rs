use super::dns::DnsDraft;
use super::*;
use crate::service::net::dns::{DnsError, DohConfig, PRESETS};
use crate::ui::settings::window::{SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell};
use eframe::egui::Vec2;

fn manual(host: &str, port: &str) -> NetworkState {
    let mut state = NetworkState::default();
    state.load(&ProxyConfig::default());
    state.draft.mode = ProxyMode::Manual;
    state.draft.host = host.to_owned();
    state.port_text = port.to_owned();
    state
}

fn active(source: Source, server: &str) -> Status {
    Status {
        mode: ProxyMode::System,
        active: Some(Active {
            source,
            server: server.to_owned(),
        }),
        problem: None,
    }
}

#[test]
fn the_draft_follows_the_saved_setting_when_it_changes_elsewhere() {
    let mut state = NetworkState::default();
    let saved = ProxyConfig {
        mode: ProxyMode::Manual,
        host: "p".to_owned(),
        port: Some(8080),
        ..ProxyConfig::default()
    };
    state.load(&saved);
    assert_eq!(state.draft, saved);
    assert_eq!(state.port_text, "8080");
    state.draft.host = "typing".to_owned();
    state.load(&saved);
    assert_eq!(
        state.draft.host, "typing",
        "an unchanged setting leaves the draft alone"
    );
    let other = ProxyConfig {
        mode: ProxyMode::Off,
        ..saved
    };
    state.load(&other);
    assert_eq!(state.draft, other);
}

#[test]
fn a_manual_proxy_with_nothing_typed_waits_without_an_error() {
    let state = manual("", "");
    assert_eq!(state.problem(), None);
    assert!(!state.can_save());
}

#[test]
fn what_is_wrong_is_said_in_words() {
    assert!(manual("", "8080").problem().unwrap().contains("host"));
    assert!(manual("proxy", "").problem().unwrap().contains("port"));
    assert!(
        manual("proxy", "99999")
            .problem()
            .unwrap()
            .contains("1 to 65535")
    );
    assert!(
        manual("proxy", "0")
            .problem()
            .unwrap()
            .contains("1 to 65535")
    );
    assert!(
        manual("proxy", "http")
            .problem()
            .unwrap()
            .contains("1 to 65535")
    );
    assert!(
        manual("http://proxy", "80")
            .problem()
            .unwrap()
            .contains("http://")
    );
    assert_eq!(manual("proxy", "8080").problem(), None);
}

/// The port field is only on the page in Manual mode, so what is typed in it cannot hold up the
/// other two: switching to System or Off after a typo must save.
#[test]
fn a_bad_port_only_matters_while_the_proxy_is_manual() {
    let mut state = manual("proxy", "abc");
    assert!(state.problem().is_some());
    assert!(state.save().is_none());
    for mode in [ProxyMode::System, ProxyMode::Off] {
        state.draft.mode = mode;
        assert_eq!(state.problem(), None, "{mode:?}");
        let Some(NetworkAction::SaveProxy { config, .. }) = state.save() else {
            panic!("{mode:?} should save with a bad port left behind");
        };
        assert_eq!(config.mode, mode);
        assert_eq!(config.port, None);
    }
}

#[test]
fn the_no_proxy_list_is_checked_where_its_field_is_shown() {
    let mut state = NetworkState::default();
    state.load(&ProxyConfig::default());
    state.draft.no_proxy = "10.0.0.0/8".to_owned();
    for mode in [ProxyMode::System, ProxyMode::Manual] {
        state.draft.mode = mode;
        state.draft.host = "proxy".to_owned();
        state.port_text = "8080".to_owned();
        assert!(state.problem().unwrap().contains("10.0.0.0/8"), "{mode:?}");
        assert!(state.save().is_none(), "{mode:?}");
    }
    // Off hides the list, so it cannot block turning the proxy off.
    state.draft.mode = ProxyMode::Off;
    assert_eq!(state.problem(), None);
    assert!(state.save().is_some());
}

#[test]
fn system_and_off_save_straight_away() {
    let mut state = NetworkState::default();
    state.load(&ProxyConfig::default());
    for mode in [ProxyMode::System, ProxyMode::Off] {
        state.draft.mode = mode;
        let Some(NetworkAction::SaveProxy { config, password }) = state.save() else {
            panic!("{mode:?} should save");
        };
        assert_eq!(config.mode, mode);
        assert_eq!(password, PasswordChange::Keep);
    }
}

#[test]
fn a_manual_save_trims_and_carries_the_port() {
    let mut state = manual("  proxy.example ", " 8080 ");
    state.draft.username = " me ".to_owned();
    let Some(NetworkAction::SaveProxy { config, .. }) = state.save() else {
        panic!("should save");
    };
    assert_eq!(config.host, "proxy.example");
    assert_eq!(config.port, Some(8080));
    assert_eq!(config.username, "me");
}

#[test]
fn a_password_is_sent_once_and_then_forgotten_by_the_page() {
    let mut state = manual("proxy", "8080");
    state.password_input = "s3cret".to_owned();
    let Some(NetworkAction::SaveProxy { password, .. }) = state.save() else {
        panic!("should save");
    };
    assert_eq!(password, PasswordChange::Set("s3cret".to_owned()));
    assert!(state.password_input.is_empty());
    let Some(NetworkAction::SaveProxy { password, .. }) = state.save() else {
        panic!("should save");
    };
    assert_eq!(password, PasswordChange::Keep);
}

#[test]
fn removing_the_password_is_asked_once() {
    let mut state = manual("proxy", "8080");
    state.removing_password = true;
    let Some(NetworkAction::SaveProxy { password, .. }) = state.save() else {
        panic!("should save");
    };
    assert_eq!(password, PasswordChange::Remove);
    assert!(!state.removing_password);
}

#[test]
fn the_badge_says_what_is_in_use() {
    let (text, tone) = badge(&active(Source::System, "127.0.0.1:7890"));
    assert_eq!(text, "Using 127.0.0.1:7890 from the system");
    assert_eq!(tone, Tone::Good);
    assert_eq!(
        badge(&active(Source::Environment, "p:1")).0,
        "Using p:1 from the environment"
    );
    for (mode, text) in [
        (ProxyMode::System, "Connecting directly"),
        (ProxyMode::Off, "Proxy off"),
        (ProxyMode::Manual, "No proxy server set"),
    ] {
        let (shown, tone) = badge(&Status {
            mode,
            active: None,
            problem: None,
        });
        assert_eq!(shown, text);
        assert_eq!(tone, Tone::Neutral);
    }
}

#[test]
fn every_mode_has_a_hint() {
    for mode in [ProxyMode::System, ProxyMode::Manual, ProxyMode::Off] {
        assert!(!mode_hint(mode).is_empty());
    }
}

fn dns_draft() -> DnsDraft {
    let mut dns = DnsDraft::default();
    dns.load(&DohConfig::default());
    dns
}

#[test]
fn dns_saves_while_the_manual_proxy_is_unfinished() {
    let mut state = manual("", "");
    assert!(state.save().is_none());
    state.dns.load(&DohConfig::default());
    state.dns.draft.enabled = true;
    assert!(state.dns.save().is_some_and(|saved| saved.enabled));
}

#[test]
fn a_bad_dns_server_holds_up_only_the_dns_setting() {
    let mut state = manual("proxy", "8080");
    state.dns.load(&DohConfig::default());
    state.dns.draft.enabled = true;
    state.dns.draft.endpoint = "http://dns.example/".to_owned();
    assert!(state.dns.problem().is_some());
    assert!(state.dns.save().is_none());
    assert!(state.save().is_some());
    state.dns.draft.endpoint = "  ".to_owned();
    assert_eq!(
        state.dns.problem().as_deref(),
        Some("Enter a DNS server URL.")
    );
}

/// Everything either form can find wrong is worded in the user's language.
#[test]
fn what_stops_a_save_is_translated() {
    use crate::i18n::{Locale, with_locale};
    with_locale(Locale::PSEUDO, || {
        let translated = |problem: Option<String>| {
            let problem = problem.expect("a problem");
            assert!(problem.starts_with('['), "{problem}");
            problem
        };
        let mut dns = dns_draft();
        dns.draft.enabled = true;
        dns.draft.system_names = "10.0.0.0/8".to_owned();
        assert!(translated(dns.problem()).contains("10.0.0.0/8"));

        let mut state = manual("proxy", "8080");
        state.draft.no_proxy = "10.0.0.0/8".to_owned();
        assert!(translated(state.problem()).contains("10.0.0.0/8"));
        state.draft.no_proxy.clear();
        for (host, port) in [("http://proxy/", "8080"), ("", "8080"), ("proxy", "")] {
            state.draft.host = host.to_owned();
            state.port_text = port.to_owned();
            translated(state.problem());
        }
    });
}

#[test]
fn custom_stays_picked_while_its_url_is_still_a_presets() {
    let mut dns = dns_draft();
    assert!(!dns.custom);
    dns.custom = true;
    dns.draft.enabled = true;
    let saved = dns.save().unwrap();
    dns.load(&saved);
    assert!(dns.custom, "a save does not move the choice back");
    // A setting with a server of one's own opens on Custom.
    let mut own = DnsDraft::default();
    own.load(&DohConfig {
        endpoint: "https://dns.example/dns-query".to_owned(),
        ..DohConfig::default()
    });
    assert!(own.custom);
}

#[test]
fn a_failed_check_says_what_to_do() {
    use super::dns::failure;
    assert!(failure(&DnsError::Status(505)).contains("HTTP/2"));
    assert!(failure(&DnsError::Status(404)).contains("404"));
    assert!(failure(&DnsError::TimedOut).contains("in time"));
}

/// The page in the Settings window's size, in both themes; with `DEGENVIEW_GALLERY_DIR` set the
/// pictures are written out to look at.
#[test]
fn the_network_page_draws_in_every_mode_and_both_themes() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::theme::AppTheme;
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let _ = ProxyPasswordStore::shared();
    let cases = [
        (
            "system",
            ProxyConfig::default(),
            active(Source::System, "127.0.0.1:7890"),
        ),
        (
            "manual",
            ProxyConfig {
                mode: ProxyMode::Manual,
                protocol: Protocol::Socks5,
                host: "127.0.0.1".to_owned(),
                port: Some(1080),
                username: "me".to_owned(),
                no_proxy: "example.com, *.corp.test".to_owned(),
            },
            Status {
                mode: ProxyMode::Manual,
                active: Some(Active {
                    source: Source::Manual,
                    server: "127.0.0.1:1080 (SOCKS5)".to_owned(),
                }),
                problem: None,
            },
        ),
        (
            "off",
            ProxyConfig {
                mode: ProxyMode::Off,
                ..ProxyConfig::default()
            },
            Status {
                mode: ProxyMode::Off,
                active: None,
                problem: None,
            },
        ),
    ];
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (case, config, status) in &cases {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, 0.0));
            theme::apply(&screen.ctx, app_theme);
            let mut state = NetworkState::default();
            let mut actions = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut page,
                        SettingsSection::Network,
                        crate::i18n::tr!("Configure the proxy and DNS resolver DegenView uses for network connections."),
                        |ui| {
                            body(
                                ui,
                                &mut state,
                                &NetworkInput {
                                    config,
                                    doh: &DohConfig::default(),
                                    status,
                                    dns_check: None,
                                },
                                &mut actions,
                            )
                        },
                    );
                }));
            }
            assert!(actions.is_empty(), "{case}: drawing alone saved something");
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-network-{case}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}

/// The page in the pseudo-locale, in both themes: text without brackets was never put through
/// `tr!`, and a label that is cut shows its missing `]`. With `DEGENVIEW_GALLERY_DIR` set the
/// pictures are written out to look at.
#[test]
fn the_network_page_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::theme::AppTheme;
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let _ = ProxyPasswordStore::shared();
    let config = ProxyConfig {
        mode: ProxyMode::Manual,
        protocol: Protocol::Socks5,
        host: "127.0.0.1".to_owned(),
        port: Some(1080),
        username: "me".to_owned(),
        no_proxy: "example.com, *.corp.test".to_owned(),
    };
    let status = Status {
        mode: ProxyMode::Manual,
        active: Some(Active {
            source: Source::Manual,
            server: "127.0.0.1:1080 (SOCKS5)".to_owned(),
        }),
        problem: None,
    };
    let doh = DohConfig {
        enabled: true,
        endpoint: "https://dns.example/dns-query".to_owned(),
        system_names: "corp.example.com".to_owned(),
    };
    let check = DnsCheck {
        config: doh.clone(),
        outcome: Some(Err(DnsError::TimedOut)),
    };
    with_locale(Locale::PSEUDO, || {
        for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, -820.0));
            theme::apply(&screen.ctx, app_theme);
            let mut state = NetworkState::default();
            let mut actions = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut page,
                        SettingsSection::Network,
                        crate::i18n::tr!(
                            "Configure the proxy and DNS resolver DegenView uses for network connections."
                        ),
                        |ui| {
                            body(
                                ui,
                                &mut state,
                                &NetworkInput {
                                    config: &config,
                                    doh: &doh,
                                    status: &status,
                                    dns_check: Some(&check),
                                },
                                &mut actions,
                            )
                        },
                    );
                }));
            }
            assert!(actions.is_empty(), "drawing alone saved something");
            // HTTP and SOCKS5 are protocol names; the rest are the servers' own names and what
            // was typed into the fields.
            let known: Vec<&str> = ["HTTP", "SOCKS5"]
                .into_iter()
                .chain([config.no_proxy.as_str(), &doh.endpoint, &doh.system_names])
                .chain(PRESETS.iter().map(|preset| preset.name))
                .collect();
            let loose = crate::ui::trade::pseudo_text::untranslated(
                last.as_ref().expect("a frame"),
                &known,
            );
            assert!(
                loose.is_empty(),
                "{theme_name}: text not through tr!: {loose:?}"
            );
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-network-pseudo-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    });
}

/// The DNS card in each of its states, below an untouched proxy; with `DEGENVIEW_GALLERY_DIR` set
/// the pictures are written out to look at.
#[test]
fn the_dns_card_draws_in_every_state_and_both_themes() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::theme::AppTheme;
    use std::time::Duration;
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let config = ProxyConfig::default();
    let status = Status {
        mode: ProxyMode::System,
        active: None,
        problem: None,
    };
    let on = |endpoint: &str| DohConfig {
        enabled: true,
        endpoint: endpoint.to_owned(),
        ..DohConfig::default()
    };
    let cases = [
        ("off", DohConfig::default(), None),
        ("checking", on(PRESETS[0].url), Some(None)),
        (
            "answers",
            on(PRESETS[1].url),
            Some(Some(Ok(Duration::from_millis(23)))),
        ),
        (
            "fails",
            on("https://dns.quad9.net/dns-query"),
            Some(Some(Err(DnsError::Status(505)))),
        ),
    ];
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (case, doh, outcome) in &cases {
            let check = outcome.clone().map(|outcome| DnsCheck {
                config: doh.clone(),
                outcome,
            });
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, -420.0));
            theme::apply(&screen.ctx, app_theme);
            let mut state = NetworkState::default();
            let mut actions = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut page,
                        SettingsSection::Network,
                        crate::i18n::tr!(
                            "Configure the proxy and DNS resolver DegenView uses for network connections."
                        ),
                        |ui| {
                            body(
                                ui,
                                &mut state,
                                &NetworkInput {
                                    config: &config,
                                    doh,
                                    status: &status,
                                    dns_check: check.as_ref(),
                                },
                                &mut actions,
                            )
                        },
                    );
                }));
            }
            assert!(actions.is_empty(), "{case}: {actions:?}");
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-network-dns-{case}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}

/// An enabled server nobody has tried yet is tried as soon as the page shows it.
#[test]
fn an_untried_server_is_checked_when_the_page_shows_it() {
    use crate::ui::render_tests::Screen;
    let doh = DohConfig {
        enabled: true,
        ..DohConfig::default()
    };
    let status = Status {
        mode: ProxyMode::System,
        active: None,
        problem: None,
    };
    let mut screen = Screen::new(WINDOW_SIZE);
    let mut state = NetworkState::default();
    let mut actions = Vec::new();
    screen.run(Vec::new(), |ui| {
        body(
            ui,
            &mut state,
            &NetworkInput {
                config: &ProxyConfig::default(),
                doh: &doh,
                status: &status,
                dns_check: None,
            },
            &mut actions,
        )
    });
    assert_eq!(actions.first(), Some(&NetworkAction::CheckDns(doh)));
}
