use super::*;
use crate::model::pine::script::{ScriptDraft, ScriptType};
use crate::model::watchlist::WatchlistInstrument;
use crate::store::DOCUMENT_TABLES;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const SOURCE: &str = "//@version=6\nindicator(\"Règle\")\nplot(close)\n";

fn phrase() -> Passphrase {
    Passphrase::new("fixed test restore passphrase".into())
}

fn profile() -> (tempfile::TempDir, SharedStore) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("profile.sqlite")).unwrap();
    (root, Arc::new(Mutex::new(store)))
}

fn populate(directory: &Path, store: &SharedStore, title: &str) -> String {
    let mut library = scripts(directory);
    let script = library
        .create(title, ScriptType::Indicator, Some(SOURCE), false)
        .unwrap();
    let script = library
        .save(&script.id, &SOURCE.replace("close", "open"))
        .unwrap();
    library.set_favorite(&script.id, true).unwrap();
    library
        .save_draft(&ScriptDraft {
            script_id: script.id.clone(),
            source: SOURCE.replace("close", "high"),
            modified_at_ms: 21,
            based_on_revision_id: script.latest_revision_id.clone(),
        })
        .unwrap();
    let store = lock(store);
    let mut favorites = Watchlist::new(title);
    favorites.is_favorites = true;
    favorites.add_section("Indices", None).unwrap();
    favorites
        .add(
            WatchlistInstrument::from_market(DataSource::Binance, "BTCUSDT", "BTCUSDT"),
            None,
        )
        .unwrap();
    store
        .set_setting(
            "watchlist.symbolDisplay",
            &json!({
                favorites.id.to_string(): crate::model::watchlist::WatchlistSymbolDisplay::Ticker
            }),
        )
        .unwrap();
    store
        .replace_documents("watchlist", &[favorites, Watchlist::new("Empty")])
        .unwrap();
    let mut chart = json!({
        "id": 8, "symbol": "BTCUSDT", "source": "binance", "y_zoom": 1.0, "indicators": crate::model::IndicatorConfig::default(),
        "pine_instances": [{
            "id": 1, "script_id": script.id, "name": title, "source": SOURCE
        }]
    });
    let image = image::RgbaImage::from_pixel(32, 24, image::Rgba([1, 2, 3, 5]));
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        image.as_raw(),
        32,
        24,
        image::ExtendedColorType::Rgba8,
    )
    .unwrap();
    let asset = crate::service::annotation::ingest::ingest(&png)
        .unwrap()
        .stored();
    store.put_asset(&asset).unwrap();
    let drawing = crate::model::Drawing::build_with(
        crate::model::Tool::Image,
        1,
        &[crate::model::Anchor {
            time_ms: 1_000,
            price: 100.,
        }],
        Default::default(),
        &crate::model::annotation::image_content::Content::Image(
            crate::model::annotation::image_content::ImageContent::new(
                asset.id,
                "A picture",
                [32, 24],
            ),
        ),
    );
    let mut drawings = crate::model::drawings::market::MarketDrawings::default();
    drawings.put("BINANCE:BTCUSDT", vec![drawing.unwrap()]);
    chart["drawings"] = serde_json::to_value(drawings).unwrap();
    let layout: SavedView = serde_json::from_value(json!({
        "id": 31, "name": title, "timeframe": "Hour", "created_at_ms": 1, "charts": [chart]
    }))
    .unwrap();
    store.replace_documents("saved_view", &[layout]).unwrap();
    let tab: PersistedTab = serde_json::from_value(json!({
        "id": 3, "timeframe": "Hour", "watchlist_visible": true, "charts": [chart],
        "columns": [{"id": 9, "chart_ids": [8]}], "focused": 8, "active_view": 31,
        "custom_title": "Unsaved",
        "unsaved": {"layout": {"timeframe": "Hour", "configs": [], "columns": []}}
    }))
    .unwrap();
    let blank: PersistedTab = serde_json::from_value(json!({
        "id": 4, "timeframe": "Hour", "watchlist_visible": true,
        "charts": [], "columns": [], "focused": null, "start_blank": true
    }))
    .unwrap();
    store.replace_documents("tab", &[tab, blank]).unwrap();
    store.set_setting(SELECTED_TAB, &3u64).unwrap();
    store.set_setting("appTheme", &"Light").unwrap();
    store
        .set_setting("timeframePicker.pinned", &vec!["22m"])
        .unwrap();
    store
        .set_setting("timeframePicker.hidden", &["5m"])
        .unwrap();
    store
        .set_chart_timezone(crate::model::timezone::ChartTimezone::Tokyo)
        .unwrap();
    store
        .set_language_preference(crate::i18n::Preference::Fixed(crate::i18n::Locale::ENGLISH))
        .unwrap();
    let mut themes = crate::model::app_theme::AppThemeBook::default();
    let nord =
        crate::model::app_theme::AppThemeRef::BuiltIn(crate::model::app_theme::AppBuiltIn::Nord);
    let theme = themes.create(2_000, title, nord, 1).unwrap();
    store.replace_app_themes(themes.saved()).unwrap();
    let mut slots = crate::model::app_theme::AppThemeSlots::default();
    slots.set(false, crate::model::app_theme::AppThemeRef::Custom(theme));
    store.set_app_theme_slots(&slots).unwrap();
    script.id
}

#[test]
fn round_trip_over_clean_and_populated_profiles_and_undo_preserve_excluded_settings() {
    let (source, source_store) = profile();
    let source_id = populate(source.path(), &source_store, "Café 日本語");
    let (transfer, _) = profile();
    let path = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &path, &phrase()).unwrap();
    let expected = capture(&lock(&source_store), &scripts(source.path())).unwrap();

    for populated in [false, true] {
        let (target, target_store) = profile();
        let other_id = populated.then(|| populate(target.path(), &target_store, "Before"));
        let target_path = target.path();
        lock(&target_store)
            .set_setting("net.proxy", &"local proxy")
            .unwrap();
        lock(&target_store)
            .set_setting("unknown.preference", &false)
            .unwrap();
        lock(&target_store).set_setting(NEXT_TAB, &89u64).unwrap();
        let local_series = degenview_data_core::SymbolDefinition::new(
            degenview_data_core::SymbolCode::parse("LOCAL_ONLY").unwrap(),
            "local-file",
            degenview_data_core::DataKind::Ticks,
        );
        let local_source = degenview_data::source::SourceDefinition {
            id: "local-file".into(),
            name: "Local file".into(),
            enabled: false,
            connector: degenview_data::source::Connector::File {
                path: "/local/series.csv".into(),
                format: degenview_data::decode::Format::Csv {
                    delimiter: ',',
                    header: true,
                },
                watch: false,
            },
            mapping: degenview_data::mapping::Mapping::new(
                "time",
                degenview_data::mapping::ValueColumns::Ticks {
                    price: "price".into(),
                },
            ),
            aliases: Default::default(),
        };
        lock(&target_store)
            .save_data_catalog(
                std::slice::from_ref(&local_source),
                std::slice::from_ref(&local_series),
            )
            .unwrap();
        let before = capture(&lock(&target_store), &scripts(target_path)).unwrap();

        // Dropping a review is cancellation, including when the same file is reviewed later.
        let first = review(target_path, &target_store, path.clone(), phrase()).unwrap();
        assert_eq!(first.counts()[0], (usize::from(populated) * 2, 2));
        drop(first);
        assert!(
            capture(&lock(&target_store), &scripts(target_path))
                .unwrap()
                .scripts
                == before.scripts
        );

        let reviewed = review(target_path, &target_store, path.clone(), phrase()).unwrap();
        let undo_path = reviewed.recovery.clone();
        restore(target_path, &target_store, reviewed).unwrap();
        let mut restored = capture(&lock(&target_store), &scripts(target_path)).unwrap();
        restored.created_ms = expected.created_ms;
        assert!(restored == expected);
        assert_eq!(restored.scripts[0].id, source_id);
        assert_eq!(restored.assets.len(), 1);
        assert!(restored.tabs[1].workspace().unwrap().start_blank);
        assert_eq!(lock(&target_store).data_series(), [local_series]);
        assert_eq!(lock(&target_store).data_sources(), [local_source]);
        assert_eq!(
            lock(&target_store)
                .setting::<String>("net.proxy")
                .as_deref(),
            Some("local proxy")
        );
        assert_eq!(
            lock(&target_store).setting::<bool>("unknown.preference"),
            Some(false)
        );
        assert_eq!(lock(&target_store).setting::<u64>(NEXT_TAB), Some(89));

        let undo_bytes = fs::read(&undo_path).unwrap();
        let undo = review(target_path, &target_store, undo_path.clone(), phrase()).unwrap();
        assert_ne!(undo.recovery, undo_path);
        restore(target_path, &target_store, undo).unwrap();
        assert_eq!(fs::read(undo_path).unwrap(), undo_bytes);
        let mut undone = capture(&lock(&target_store), &scripts(target_path)).unwrap();
        undone.created_ms = before.created_ms;
        assert!(undone == before);
        assert_eq!(
            undone.scripts.first().map(|script| script.id.as_str()),
            other_id.as_deref()
        );
    }
}

#[test]
fn a_new_document_table_requires_a_backup_decision() {
    for table in DOCUMENT_TABLES {
        assert!(
            matches!(
                table,
                "saved_view"
                    | "watchlist"
                    | "chart_template"
                    | "drawing_template"
                    | "editor_theme"
                    | "app_theme"
                    | "synced_drawing"
                    | "drawing_asset"
                    | "tab"
                    | "drawing"
                    | "portfolio"
                    | "paper_account"
                    | "price_alert"
                    | "webhook_endpoint"
                    | "pine_alert_subscription"
                    | "mcp_client"
                    | "data_series"
                    | "data_source"
            ),
            "{table} needs a backup decision"
        );
    }
}

#[test]
fn fixed_v1_profile_decodes_using_the_typed_payload() {
    let (directory, _) = profile();
    let file = directory.path().join("fixture.dgvbackup");
    fs::write(
        &file,
        include_bytes!("envelope/fixtures/empty-v1.dgvbackup"),
    )
    .unwrap();
    let payload: Payload =
        backup::read(&file, &Passphrase::new("固定 v1 passphrase".into())).unwrap();
    payload.validate().unwrap();
    assert_eq!(payload.counts(), [0; 13]);
}

#[test]
fn sync_exclusive_access_and_external_edits_block_replacement() {
    let (source, source_store) = profile();
    let (target, target_store) = profile();
    populate(source.path(), &source_store, "Source");
    populate(target.path(), &target_store, "Target");
    let transfer = tempfile::tempdir().unwrap();
    let input = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &input, &phrase()).unwrap();
    let reviewed = review(target.path(), &target_store, input.clone(), phrase()).unwrap();
    let agent = agent_lease(target.path()).unwrap();
    assert!(matches!(
        restore(target.path(), &target_store, reviewed),
        Err(Error::Busy)
    ));
    drop(agent);
    let reviewed = review(target.path(), &target_store, input.clone(), phrase()).unwrap();
    fs::write(
        target.path().join("Scripts/Target.pine"),
        SOURCE.replace("close", "low"),
    )
    .unwrap();
    assert!(matches!(
        restore(target.path(), &target_store, reviewed),
        Err(Error::Changed)
    ));
    {
        let store = lock(&target_store);
        let mut state = store.ensure_sync_state("test", "test").unwrap();
        state.enabled = true;
        store.save_sync_state(&state).unwrap();
    }
    assert!(matches!(
        review(target.path(), &target_store, input, phrase()),
        Err(Error::Sync)
    ));
}

#[test]
fn rejects_typed_missing_assets_unsafe_names_and_future_payloads() {
    let (source, source_store) = profile();
    populate(source.path(), &source_store, "Source");
    let mut payload = capture(&lock(&source_store), &scripts(source.path())).unwrap();
    // A picture no drawing names is not part of a backup.
    let mut unused = payload.assets[0].clone();
    unused.id = "0".repeat(64);
    payload.assets.push(unused);
    assert!(matches!(payload.validate(), Err(Error::Content)));
    payload.assets.pop();
    payload.scripts[0].name = "../outside".into();
    assert!(matches!(payload.validate(), Err(Error::ScriptFiles)));
    let mut value: Value = serde_json::to_value(payload).unwrap();
    value.as_object_mut().unwrap().remove("watchlists");
    assert!(serde_json::from_value::<Payload>(value).is_err());
}

#[test]
fn startup_recovers_after_each_rename_and_on_both_sides_of_commit() {
    let (source, source_store) = profile();
    let (transfer, _) = profile();
    populate(source.path(), &source_store, "Shared name");
    let path = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &path, &phrase()).unwrap();

    // Two source-file renames and four metadata renames. The name is shared, but the
    // portable script IDs and metadata differ.
    for interruption in 0..=7 {
        let (target, target_store) = profile();
        let original_id = populate(target.path(), &target_store, "Shared name");
        let target_path = target.path();
        let library = scripts(target_path);
        fs::write(target_path.join("Scripts/Unmanaged.txt"), "keep").unwrap();
        let review = review(target_path, &target_store, path.clone(), phrase()).unwrap();
        let plan = journal::prepare(target_path, &library, &review).unwrap();
        let selected = if interruption == 7 {
            let store = lock(&target_store);
            store
                .in_transaction(|| {
                    plan.install(target_path)?;
                    review.incoming.apply(&store)?;
                    store.set_setting(COMMIT_MARKER, &plan.id)?;
                    Ok::<_, Error>(())
                })
                .unwrap();
            review.incoming.scripts[0].id.clone()
        } else {
            if interruption != 0 {
                let mut moves = 0;
                let result = plan.install_steps(target_path, || {
                    moves += 1;
                    if moves == interruption {
                        Err(Error::Changed)
                    } else {
                        Ok(())
                    }
                });
                assert!(matches!(result, Err(Error::Changed)));
            }
            original_id
        };
        drop(target_store);
        let reopened = Store::open(&target_path.join("profile.sqlite")).unwrap();
        recover(target_path, &reopened).unwrap();
        recover(target_path, &reopened).unwrap();
        assert_eq!(library.backup_scripts().unwrap()[0].id, selected);
        assert_eq!(
            fs::read_to_string(target_path.join("Scripts/Unmanaged.txt")).unwrap(),
            "keep"
        );
        assert_eq!(review.recovery.exists(), interruption == 7);
        let restored = reopened.saved_views();
        assert_eq!(
            restored[0].charts[0].pine_instances[0].script_id.as_deref(),
            Some(selected.as_str())
        );
    }
}

#[test]
fn a_failed_database_write_rolls_back_script_renames_and_keeps_the_previous_recovery() {
    let (source, source_store) = profile();
    let (transfer, _) = profile();
    let (target, target_store) = profile();
    populate(source.path(), &source_store, "Incoming");
    let saved_id = populate(target.path(), &target_store, "Before");
    let input = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &input, &phrase()).unwrap();
    let review = review(target.path(), &target_store, input, phrase()).unwrap();
    fs::write(&review.recovery, b"previous recovery").unwrap();
    let recovery = review.recovery.clone();
    lock(&target_store)
        .raw_connection()
        .execute_batch(
            "CREATE TRIGGER refused_restore BEFORE DELETE ON watchlist
         BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
        )
        .unwrap();
    assert!(matches!(
        restore(target.path(), &target_store, review),
        Err(Error::Storage(_))
    ));
    assert_eq!(
        scripts(target.path()).backup_scripts().unwrap()[0].id,
        saved_id
    );
    assert_eq!(fs::read(&recovery).unwrap(), b"previous recovery");
    assert!(!journal::pending(target.path()).unwrap());
}

/// Nothing that the app itself lets dangle may make a profile impossible to back up or restore.
#[test]
fn dangling_references_the_app_allows_still_export_and_restore() {
    use crate::model::portfolio::card::{CardKind, PortfolioCard};
    let (source, source_store) = profile();
    let (transfer, _) = profile();
    let (target, target_store) = profile();
    let script = populate(source.path(), &source_store, "Source");
    scripts(source.path()).delete(&script).unwrap();
    // Added outside the app, and not yet seen by Pine Studio.
    fs::write(source.path().join("Scripts/Loose.pine"), SOURCE).unwrap();
    {
        let store = lock(&source_store);
        store
            .raw_connection()
            .execute("DELETE FROM drawing_asset", [])
            .unwrap();
        let mut layouts = store.saved_views();
        let mut lists: Vec<Watchlist> = store.documents("watchlist");
        lists[0].name = "漢".repeat(200);
        for id in [None, Some(7), Some(9)] {
            let card = PortfolioCard::new(CardKind::Value, id);
            lists[0]
                .add(WatchlistInstrument::for_card(card, "Gone"), None)
                .unwrap();
        }
        layouts[0].charts[0].card = Some(PortfolioCard::new(CardKind::Value, Some(7)));
        store.replace_documents("watchlist", &lists).unwrap();
        store.replace_documents("saved_view", &layouts).unwrap();
        // The open tab still names a layout, a default template and a theme that are gone.
        let mut tabs: Vec<Value> = store.documents("tab");
        tabs[0]["active_view"] = json!(999);
        for (position, tab) in tabs.iter().enumerate() {
            store
                .raw_connection()
                .execute(
                    "UPDATE tab SET payload = ?1 WHERE position = ?2",
                    rusqlite::params![tab.to_string(), position as i64],
                )
                .unwrap();
        }
        store
            .set_setting("chart.defaultTemplate", &12_345u64)
            .unwrap();
        store.set_setting(SELECTED_TAB, &77u64).unwrap();
    }
    let path = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &path, &phrase()).unwrap();
    let reviewed = review(target.path(), &target_store, path, phrase()).unwrap();
    assert_eq!(reviewed.retargeted_cards, 3);
    restore(target.path(), &target_store, reviewed).unwrap();

    let store = lock(&target_store);
    assert_eq!(
        store.saved_views()[0].charts[0].card.unwrap().portfolio_id,
        None
    );
    let lists: Vec<Watchlist> = store.documents("watchlist");
    let cards: Vec<_> = lists[0].instruments().filter_map(|row| row.card).collect();
    // Three cards of one kind now cover all portfolios, which is one row.
    assert_eq!(cards, [PortfolioCard::new(CardKind::Value, None)]);
    let names: Vec<_> = scripts(target.path())
        .backup_scripts()
        .unwrap()
        .into_iter()
        .map(|script| script.name.clone())
        .collect();
    assert_eq!(names, ["Loose"]);
}

#[test]
fn a_restore_keeps_pictures_and_forgets_the_icloud_binding() {
    let (source, source_store) = profile();
    let (transfer, _) = profile();
    let (target, target_store) = profile();
    let path = transfer.path().join("test.dgvbackup");
    export(source.path(), &source_store, &path, &phrase()).unwrap();
    populate(target.path(), &target_store, "Before");
    {
        let store = lock(&target_store);
        let mut state = store.ensure_sync_state("test", "test").unwrap();
        state.account_hash = Some("account".into());
        state.initial_sync_done = true;
        store.save_sync_state(&state).unwrap();
    }
    let reviewed = review(target.path(), &target_store, path, phrase()).unwrap();
    restore(target.path(), &target_store, reviewed).unwrap();
    let store = lock(&target_store);
    assert!(store.saved_views().is_empty());
    assert_eq!(store.asset_ids().unwrap().len(), 1);
    // Turning sync on again asks how to combine, so nothing is deleted from iCloud.
    let state = store.sync_state().unwrap().unwrap();
    assert_eq!(state.account_hash, None);
    assert!(!state.initial_sync_done);
}

#[test]
fn instances_share_a_profile_and_a_restore_needs_to_be_alone() {
    let (directory, store) = profile();
    let store = lock(&store);
    let first = Profile::open(directory.path(), &store).unwrap();
    let second = Profile::open(directory.path(), &store).unwrap();
    assert!(matches!(first.claim(), Err(Error::Busy)));
    drop(second);
    first.claim().unwrap();
    assert!(matches!(
        Profile::open(directory.path(), &store),
        Err(Error::Busy)
    ));
    first.share();
    Profile::open(directory.path(), &store).unwrap();
}

#[test]
fn portfolio_cards_keep_their_portfolio_and_pine_alerts_cannot_rebind() {
    use crate::model::portfolio::{
        Portfolio,
        card::{CardKind, PortfolioCard},
    };
    let (source, source_store) = profile();
    let (target, target_store) = profile();
    populate(source.path(), &source_store, "Source");
    let target_id = populate(target.path(), &target_store, "Target");
    let local = capture(&lock(&target_store), &scripts(target.path())).unwrap();
    let mut incoming = capture(&lock(&source_store), &scripts(source.path())).unwrap();

    let card = Some(PortfolioCard::new(CardKind::Value, Some(1)));
    incoming.layouts[0].charts[0].card = card;
    let source_guard = lock(&source_store);
    let portfolio = Portfolio::new(1, "Mine", 100);
    source_guard
        .replace_documents("portfolio", std::slice::from_ref(&portfolio))
        .unwrap();
    incoming.portfolio_dependencies =
        validation::portfolios(&source_guard, incoming.portfolio_ids()).unwrap();
    let target_guard = lock(&target_store);
    target_guard
        .replace_documents("portfolio", &[portfolio])
        .unwrap();
    let here = validation::portfolios(&target_guard, incoming.portfolio_ids()).unwrap();
    assert_eq!(incoming.retarget_cards(&here), 0);
    assert_eq!(incoming.layouts[0].charts[0].card, card);
    target_guard
        .replace_documents(
            "portfolio",
            &[Portfolio::new(1, "Unrelated portfolio", 200)],
        )
        .unwrap();
    let here = validation::portfolios(&target_guard, incoming.portfolio_ids()).unwrap();
    assert_eq!(incoming.retarget_cards(&here), 1);
    assert!(incoming.portfolio_dependencies.is_empty());

    let subscription: crate::model::alert::pine::PineAlertSubscription =
        serde_json::from_value(json!({
            "id": 41, "workspace_id": 3, "chart_id": 8, "instance_id": 1, "script_id": target_id,
            "script_name": "Target", "symbol_key": "BINANCE:BTCUSDT", "timeframe": "1h",
            "source_hash": crate::store::scripts::hash_source(SOURCE), "created_at_ms": 1
        }))
        .unwrap();
    target_guard
        .replace_documents("pine_alert_subscription", &[subscription])
        .unwrap();
    assert!(matches!(
        validation::check_dependencies(&target_guard, &local, &incoming),
        Err(Error::Alert(41))
    ));
}

#[test]
#[ignore = "profiles peak memory on a transfer with about 50 MiB of image data"]
fn an_image_heavy_layout_exports_and_restores() {
    let (source, source_store) = profile();
    let (transfer, _) = profile();
    let (target, target_store) = profile();
    populate(source.path(), &source_store, "Image-heavy layout");
    {
        let store = lock(&source_store);
        let mut layouts = store.saved_views();
        let chart = &mut layouts[0].charts[0];
        let mut drawings = Vec::new();
        let mut random = 1u32;
        for id in 1..=68 {
            let rgba = image::RgbaImage::from_fn(375, 375, |_, _| {
                let mut rgba = [0; 4];
                for channel in &mut rgba {
                    random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *channel = (random >> 24) as u8;
                }
                image::Rgba(rgba)
            });
            let mut png = Vec::new();
            image::ImageEncoder::write_image(
                image::codecs::png::PngEncoder::new(&mut png),
                rgba.as_raw(),
                375,
                375,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
            let asset = StoredAsset {
                id: crate::model::encoding::sha256_hex(&png),
                mime: "image/png".into(),
                width: 375,
                height: 375,
                data: crate::model::encoding::base64_encode(&png),
            };
            store.put_asset(&asset).unwrap();
            let picture = crate::model::annotation::image_content::Content::Image(
                crate::model::annotation::image_content::ImageContent::new(
                    asset.id,
                    "Image",
                    [375, 375],
                ),
            );
            let drawing = crate::model::Drawing::build_with(
                crate::model::Tool::Image,
                id,
                &[crate::model::Anchor {
                    time_ms: 1000,
                    price: 10.0,
                }],
                Default::default(),
                &picture,
            )
            .unwrap();
            drawings.push(drawing);
        }
        chart.drawings.put("BINANCE:BTCUSDT", drawings);
        store.replace_documents("saved_view", &layouts).unwrap();
    }
    let file = transfer.path().join("large.dgvbackup");
    export(source.path(), &source_store, &file, &phrase()).unwrap();
    let len = file.metadata().unwrap().len();
    assert!(len > 40 * 1024 * 1024 && len <= backup::MAX_FILE_BYTES as u64);
    let reviewed = review(target.path(), &target_store, file, phrase()).unwrap();
    assert_eq!(reviewed.incoming.assets.len(), 69);
    restore(target.path(), &target_store, reviewed).unwrap();
    assert_eq!(lock(&target_store).asset_ids().unwrap().len(), 69);
}
