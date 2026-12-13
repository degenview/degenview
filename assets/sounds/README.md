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

## The sound is part of the alert's definition

An alert's three sound fields (`sound_enabled`, `sound` and `sound_repeat`) sync between Macs like
its condition and note, and an alert that arrives from another Mac keeps them.

An older build of DegenView knows none of the three. It reads such an alert as one with no sound
set, and its next upload of that alert carries no such fields — the apply here then removes them,
because a definition is what the cloud holds. The practical consequence: downgrading one machine
and editing any alert there turns the sound off on **every** Mac that syncs, until an upgraded
build saves that alert again. Upgrading all machines is the fix; nothing else is lost.
