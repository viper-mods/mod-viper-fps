//! # VIper FPS Framework
//!
//! A performance toolkit for GTA VI on VIper: measures frame times, shows them, and acts on them.
//!
//! * **Telemetry**: every hook call samples the game's last frame time (`GET_FRAME_TIME`) into a
//!   ring buffer: current FPS (smoothed), average FPS (frames / time), 1% and 0.1% lows, median,
//!   P99, min/max, jitter (frame-time standard deviation) and stutter share.
//! * **Overlay**: crisp outlined text and a colour-coded frame-time graph with a target line,
//!   drawn from the mod's own runtime textures through VIper's image layer.
//! * **Quality tiers** ULTRA / HIGH / MEDIUM / LOW / POTATO: post-processing (timecycle modifiers
//!   from `perf.xml`), traffic and parked-car density, rain, ambient culling radius.
//! * **Auto-tune governor**: drops a tier fast when below target, climbs back slowly with
//!   headroom, remembers tiers that failed right after climbing.
//! * **Benchmark**: 30/60/120 s captures to `mods\viper_fps\bench\bench_NNN.csv` plus a summary
//!   line in `results.txt`.
//! * **Hitch log**: frames over `spike_ms` with position and entity-pool counts, in
//!   `mods\viper_fps\hitches.csv`.
//! * **Ambient culler**: removes far-off ambient cars and people (never mission or player ones).
//! * **Insights**: every sampled frame filed by tier and by condition (traffic, crowds, objects,
//!   weather, on foot / driving / driving fast, camera turning, night, interiors, damper) and by
//!   200 m map cell, across sessions; ranked advice in the menu, on the overlay and in
//!   `mods\viper_fps\insights\insights.txt`.
//! * **Stutter control**: hitch damper (traffic cut during hitch bursts), speed guard (less
//!   traffic while driving fast), smooth post-FX fades, off-screen-only culling, adaptive hitch
//!   detection, calmer overlay refresh, and the mod's own cost on screen.
//! * **Menu** for all of it; settings persist; hot-reload safe (undoes everything on unload).
//!
//! | Action              | Default          |
//! |---------------------|------------------|
//! | `menu`              | Ctrl+Insert      |
//! | `fps_overlay`       | Ctrl+Home        |
//! | `fps_auto`          | Ctrl+End         |
//! | `fps_tier_next`     | Ctrl+PageUp      |
//! | `fps_benchmark`     | Ctrl+PageDown    |
//! | `fps_cull_now`      | Ctrl+Delete      |
//! | `fps_reset_stats`   | (unbound)        |
//! | `fps_restore`       | (unbound)        |

#![cfg_attr(target_os = "windows", no_std)]

extern crate alloc;

mod fw;
mod font;
mod governor;
mod insights;
mod menu_ui;
mod overlay;
mod stats;
mod tiers;

use alloc::rc::Rc;
use core::cell::RefCell;

use viper::{Chord, Flow, Key, Mod};

use crate::fw::Core;
use crate::menu_ui::{FpsMenu, Shared};

/// The mod's in-game text, one table per language (see `i18n/en.toml`).
pub(crate) static TR: viper::i18n::Strings = viper::i18n::Strings::new(&[
    ("en", include_str!("../i18n/en.toml")),
    ("es", include_str!("../i18n/es.toml")),
    ("pt-BR", include_str!("../i18n/pt-BR.toml")),
    ("fr", include_str!("../i18n/fr.toml")),
    ("de", include_str!("../i18n/de.toml")),
    ("it", include_str!("../i18n/it.toml")),
    ("ru", include_str!("../i18n/ru.toml")),
    ("pl", include_str!("../i18n/pl.toml")),
    ("tr", include_str!("../i18n/tr.toml")),
    ("uk", include_str!("../i18n/uk.toml")),
    ("nl", include_str!("../i18n/nl.toml")),
    ("cs", include_str!("../i18n/cs.toml")),
    ("sv", include_str!("../i18n/sv.toml")),
    ("da", include_str!("../i18n/da.toml")),
    ("nb", include_str!("../i18n/nb.toml")),
    ("fi", include_str!("../i18n/fi.toml")),
    ("ro", include_str!("../i18n/ro.toml")),
    ("hu", include_str!("../i18n/hu.toml")),
    ("el", include_str!("../i18n/el.toml")),
    ("id", include_str!("../i18n/id.toml")),
    ("vi", include_str!("../i18n/vi.toml")),
]);

/// "Culled 3 vehicles, 2 people past 300 m", in the player's language.
pub(crate) fn culled_text(vehicles: usize, people: usize, radius: f32) -> alloc::string::String {
    TR.f(
        "msg.culled",
        &[
            ("vehicles", &TR.n("msg.culled_vehicles", vehicles as u64, &[])),
            ("people", &TR.n("msg.culled_people", people as u64, &[])),
            ("radius", &alloc::format!("{radius:.0}")),
        ],
    )
}

/// Microseconds on a monotonic clock (the mod times its own work with it).
fn now_us() -> u64 {
    viper::__private::rt::sys::now_us()
}

/// Ctrl + a key from the Insert/Home/End block: nothing in the game uses those.
fn ctrl(k: Key) -> Chord {
    Chord::new(k).ctrl()
}

/// How often the overlay, governor and bookkeeping run.
const TICK_MS: u64 = 250;
/// How often the ambient culler runs (when the tier or the player turned it on).
const CULL_MS: u64 = 4000;
/// Most entities of each kind the culler removes per pass (keeps each pass cheap).
const CULL_PER_PASS: usize = 12;

viper::register!(register);

fn register(m: &mut Mod) {
    m.author("viper_fps")
        .description("FPS framework: frame-time overlay, adaptive quality governor, perf tiers, benchmarks, hitch log, ambient culler")
        .url("https://gitlab.com/viper-mods-group/viper");

    let core: Shared = Rc::new(RefCell::new(Core::default()));

    let c = core.clone();
    m.on_start(move |g| {
        c.borrow_mut().start(g)?;

        // Sample every hook call.
        let s = c.clone();
        g.every(1, move |g| {
            let t0 = now_us();
            let mut core = s.borrow_mut();
            core.sample(g);
            core.cost(now_us().saturating_sub(t0));
            Ok(Flow::Continue)
        });

        // Overlay, governor, benchmark, hitch flush.
        let t = c.clone();
        g.every(TICK_MS, move |g| {
            let t0 = now_us();
            let mut core = t.borrow_mut();
            core.tick(g);
            core.cost(now_us().saturating_sub(t0));
            Ok(Flow::Continue)
        });

        // Ambient culler.
        let k = c.clone();
        g.every(CULL_MS, move |g| {
            let t0 = now_us();
            let mut core = k.borrow_mut();
            if let Some(r) = core.cull_radius() {
                if core.bench.is_none() {
                    if let Ok((v, p)) = core.cull(g, r, CULL_PER_PASS) {
                        if v + p > 0 {
                            viper::log!("viper_fps: culled {v} vehicles, {p} peds past {r:.0} m");
                        }
                    }
                }
            }
            core.cost(now_us().saturating_sub(t0));
            Ok(Flow::Continue)
        });
        Ok(())
    });

    let c = core.clone();
    m.on_unload(move |g| {
        c.borrow_mut().shutdown(g);
        Ok(())
    });

    m.menu(ctrl(Key::Insert), FpsMenu { core: core.clone() });

    let c = core.clone();
    m.action("fps_overlay", ctrl(Key::Home), move |_| {
        let mut core = c.borrow_mut();
        core.cfg.overlay = !core.cfg.overlay;
        Ok(())
    });

    let c = core.clone();
    m.action("fps_auto", ctrl(Key::End), move |g| {
        let mut core = c.borrow_mut();
        let on = !core.cfg.auto;
        core.set_auto(on);
        g.notify(&TR.t(if on { "msg.auto_on" } else { "msg.auto_off" }))
    });

    let c = core.clone();
    m.action("fps_tier_next", ctrl(Key::PageUp), move |g| {
        let mut core = c.borrow_mut();
        let next = (core.tier + 1) % tiers::TIERS.len();
        core.set_tier(g, next, "hotkey")?;
        g.notify(&TR.f("msg.tier", &[("tier", tiers::TIERS[next].name)]))
    });

    let c = core.clone();
    m.action("fps_benchmark", ctrl(Key::PageDown), move |g| {
        let mut core = c.borrow_mut();
        if core.bench.is_some() {
            core.stop_bench(g);
        } else {
            core.start_bench(g, 60);
        }
        Ok(())
    });

    let c = core.clone();
    m.action("fps_cull_now", ctrl(Key::Delete), move |g| {
        let mut core = c.borrow_mut();
        let r = core.cull_radius().or(core.cfg.ov.cull_radius).unwrap_or(300.0);
        let (v, p) = core.cull(g, r, 64)?;
        g.notify(&culled_text(v, p, r))
    });

    let c = core.clone();
    m.unbound_action("fps_insights_report", move |g| {
        let mut core = c.borrow_mut();
        core.refresh_insights();
        core.save_insights(g);
        g.notify(&TR.f("msg.insights_written", &[("path", "mods\\viper_fps\\insights\\insights.txt")]))
    });

    let c = core.clone();
    m.unbound_action("fps_reset_stats", move |_| {
        c.borrow_mut().reset_stats();
        Ok(())
    });

    let c = core;
    m.unbound_action("fps_restore", move |g| {
        c.borrow_mut().restore_defaults(g);
        g.notify(&TR.t("msg.restored"))
    });
}
