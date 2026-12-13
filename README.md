# VIper FPS Framework (`viper_fps`)

A performance toolkit mod for VIper: it measures frame times, shows them on screen, and changes
the game to hold a frame rate.

| Part | What it does |
|---|---|
| Telemetry | Samples the game's last frame time (`GET_FRAME_TIME`) every hook call. Shows current FPS (smoothed), average FPS (frames divided by time), 1% and 0.1% lows, median, P99, min/max, jitter (frame-time standard deviation) and stutter (frames slower than twice the median). |
| Overlay | Outlined text plus a frame-time graph (green on target, yellow up to 2x, red past that) with a target line. It uses the mod's own runtime textures, which are made once and then only moved, so refreshing it uploads nothing. |
| Quality tiers | ULTRA (the game's look), HIGH, MEDIUM, LOW and POTATO. Each tier sets post-processing through a timecycle modifier from `perf.xml`, traffic and parked-car density, rain, and an ambient-culling radius. |
| Auto-tune | Drops one tier after 3 s below target and climbs back after 12 s with headroom. A tier that fails within 30 s of climbing to it is skipped for 2 min, so the tier doesn't flip back and forth. |
| Benchmark | 30, 60 or 120 s captures. Each run writes `mods\viper_fps\bench\bench_NNN.csv` (every frame) and adds a summary line to `bench\results.txt`. |
| Hitch log | Frames slower than `spike_ms` (default 50) go to `mods\viper_fps\hitches.csv` with the player's position and entity-pool counts, so you can find the places that stutter. |
| Ambient culler | Every 4 s, removes up to 12 ambient cars and 12 ambient people past the radius. VIper never lets it remove mission or player entities. |
| Insights | Every sampled frame is filed by tier, by condition and by 200 m map cell, across sessions. The conditions are traffic, crowds and objects, weather, on foot vs driving vs driving fast, fast camera turns, night, interiors and the damper being on. Comparing them gives ranked advice: which tier is the best look at your target, which tier steps buy nothing, what traffic, rain or fast driving costs, frame-pacing problems and hitch hotspots. It shows in the menu, as a TIP line on the overlay, and in `mods\viper_fps\insights\insights.txt`. |
| Stutter control | The hitch damper lowers traffic for 25 s when hitches come in a burst. The speed guard lowers traffic while you drive fast. Post-FX fade on and off instead of popping. Safe culling removes only what the camera can't see, so nothing vanishes in view. Adaptive hitch detection keeps a low FPS from counting every frame as a hitch. The overlay refresh can be slowed down, and the mod shows its own cost on screen. |
| Menu | Ctrl+Insert opens the menu for everything above. Settings persist. |
| Launcher page | `viper_fps.ui.html` is a config page for the launcher's Installed Mods tab. |

Hot reload is safe: on unload the mod clears its modifier, densities, rain and weather holds, and its textures.

## Keys (rebind in `[keys]`)

| Action | Default |
|---|---|
| `menu` | Ctrl+Insert |
| `fps_overlay` | Ctrl+Home |
| `fps_auto` | Ctrl+End |
| `fps_tier_next` | Ctrl+PageUp |
| `fps_benchmark` (start/stop, 60 s) | Ctrl+PageDown |
| `fps_cull_now` | Ctrl+Delete |
| `fps_reset_stats`, `fps_restore`, `fps_insights_report` | unbound |

## Tiers

| Tier | Post-processing removed | Traffic | Parked | Rain | Cull past |
|---|---|---|---|---|---|
| ULTRA | none | game | game | game | off |
| HIGH | grain, chromatic aberration, lens distortion | game | 85% | game | off |
| MEDIUM | + motion blur, lens flares, depth of field | 75% | 60% | game | off |
| LOW | + bloom, vignette | 50% | 35% | none | 300 m |
| POTATO | + local exposure | 25% | 10% | none | 200 m |

All the timecycle tags come from the verified list in the VIper modding skill. To change a tier,
copy `src\perf.xml` to `mods\viper_fps\perf.xml` and edit it, then pick "Reload perf.xml" in the
menu.

## Build

You need Rust (rustup) with the `x86_64-pc-windows-msvc` target. `Cargo.toml` takes VIper from
GitHub, pinned by commit, so the mod builds on its own:

```sh
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked
```

The DLL is `target/x86_64-pc-windows-msvc/release/viper_fps.dll`. On Windows, `build.bat` does the
same and copies the files to `dist\`.

Copy `viper_fps.dll`, `viper_fps.ui.html` and `viper_fps.toml` into the game's `mods` folder. You
can also drop the DLL into `hotreload\` while the game runs.

Host tests: `cargo test --target <your host triple>` (stats, governor, font and tier tables).

## Flicker sources the mod can't reach

Insights flag uneven frame pacing. If you see flicker or ghosting, it most often comes from
frame generation or DLSS in VIctory's F1 settings. Try with frame generation off, and cap FPS near
your 1% low so frames come evenly.

## Limits

- The sampler reads the frame time each time VIper's hook runs, which is anywhere from a few to a
  few dozen times a second. It takes a sample of frames, not every frame, so the lows are close
  but not exact.
- The script commands VIper exposes have no frame cap, render resolution, LOD, shadow or ped
  density control. Use VIctory's own settings (F1 in game) for those, along with DLSS and frame
  generation. This mod works with what scripts can reach: post-FX, traffic, weather and entity
  counts. Traffic, culling and weather usually save more than post-FX.
- Only one timecycle modifier is active at a time. A tier other than ULTRA replaces filters from
  other mods, such as the `filters` example. Turn on "Keep game post-FX" to stop that.
- Defaults change nothing: tier ULTRA with auto-tune off. You opt in.

## Releasing

The VIper store builds every release from this repository on GitHub Actions. Bump `version` in
`Cargo.toml`, add a `## v<version>` section to `CHANGELOG.md`, and merge the change into `main`
through a pull request. See
[docs/mod-repos.md](https://github.com/viper-community/viper/blob/main/docs/mod-repos.md).
Don't edit `.github/` or `CODEOWNERS`: they come from the VIper template.

## Credits

- **Squirtles** ([GitHub](https://github.com/Squirtles), [Discord](https://discord.gg/squirtles), [Website](https://squirtles.org), [X](https://x.com/SquirtIes)) — author
