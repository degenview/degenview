# Alert sounds

The three sounds a price alert can play: `chime.wav`, `bell.wav` and `tick.wav`.

They are **generated, not recorded**. `tools/make-alert-sounds.py` synthesises them from sine
partials with a short attack and release envelope; the script and these files are the whole
provenance. No third-party sample, recording or other copyrighted material is used, so the files
are covered by this project's licence (GPL-3.0-only) like the rest of the repository.

Each file is PCM 16-bit mono at 22 050 Hz, between 0.3 and 0.9 seconds, peak-normalised to 80% of
full scale. Together they are about 82 KB.

Regenerate them with:

```sh
tools/make-alert-sounds.py          # rewrite all three
tools/make-alert-sounds.py --check  # fail if the committed files differ
```

Changing the sound changes what every trigger sounds like, so keep this only as wide as it needs
to be (new files for new choices, not retuned ones). The player is in `src/service/sound/mod.rs`.

## Where the sound is chosen and played

A price alert holds its choice as `PriceAlert::sound_choice` (`None` is silent; otherwise a sound and a
repeat count). The engine copies the choice onto each trigger when it fires, under the master
sound switch of Settings ▸ Notifications, and that record alone decides what is heard: the WAV
plays and the notification's own chime stays silent, or the other way round, never both. See
[Alerts and webhooks](../../docs/agent-guides/alerts-webhooks.md) and, for what an older build
does with the field, [iCloud Sync](../../docs/icloud-sync.md#alerts).
