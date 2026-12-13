//! The in-game menu (Ctrl+Insert by default).

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use viper::menu::Event;
use viper::{Game, Menu, MenuHandler, Page, Result, Row};

use crate::fw::Core;
use crate::TR;
use crate::tiers::{self, TIERS};

pub type Shared = Rc<RefCell<Core>>;

const MAIN: u32 = 1;
const TIER: u32 = 2;
const TARGET: u32 = 3;
const WORLD: u32 = 4;
const RANGE: u32 = 5;
const BENCH: u32 = 6;
const LAYOUT: u32 = 7;
const STATS: u32 = 8;
const INSIGHTS: u32 = 9;
const STUTTER: u32 = 10;

const SPIKES: [f32; 5] = [33.0, 50.0, 75.0, 100.0, 150.0];
const REFRESH: [u64; 4] = [250, 500, 1000, 2000];

const TARGETS: [f32; 13] = [30.0, 40.0, 45.0, 50.0, 60.0, 72.0, 75.0, 90.0, 100.0, 120.0, 144.0, 165.0, 240.0];
const DENSITIES: [Option<f32>; 7] = [None, Some(1.0), Some(0.75), Some(0.5), Some(0.25), Some(0.1), Some(0.0)];
const RADII: [f32; 6] = [150.0, 200.0, 300.0, 400.0, 600.0, 900.0];

fn dens(d: Option<f32>) -> String {
    d.map_or_else(|| TR.t("common.by_tier"), |v| format!("{:.0}%", v * 100.0))
}

fn next_density(d: Option<f32>) -> Option<f32> {
    let i = DENSITIES.iter().position(|x| *x == d).unwrap_or(0);
    DENSITIES[(i + 1) % DENSITIES.len()]
}

pub struct FpsMenu {
    pub core: Shared,
}

fn rows(id: u32, c: &Core, now: u64) -> Vec<Row> {
    let cfg = &c.cfg;
    match id {
        MAIN => vec![
            Row::toggle(TR.t("menu.overlay"), cfg.overlay).description(TR.t("menu.overlay_desc")),
            Row::toggle(TR.t("menu.graph"), cfg.graph),
            Row::toggle(TR.t("menu.full"), cfg.full).description(TR.t("menu.full_desc")),
            Row::toggle(TR.t("menu.tips"), cfg.tips).description(TR.t("menu.tips_desc")),
            Row::toggle(TR.t("menu.auto"), cfg.auto).description(TR.t("menu.auto_desc")),
            Row::submenu(TR.t("menu.target")).detail(format!("{:.0}", cfg.target_fps)),
            Row::submenu(TR.t("menu.tier")).detail(TIERS[c.tier].name),
            Row::submenu(TR.t("menu.range")).detail(format!("{}-{}", TIERS[cfg.best].name, TIERS[cfg.worst].name)),
            Row::submenu(TR.t("menu.world")),
            Row::submenu(TR.t("menu.stutter")),
            Row::submenu(TR.t("menu.insights")).detail(format!("{}", c.insights.len())),
            Row::submenu(TR.t("menu.bench")).detail(c.last_bench.clone().unwrap_or_default()),
            Row::submenu(TR.t("menu.layout")),
            Row::submenu(TR.t("menu.stats")),
            Row::action(TR.t("menu.reset_stats")),
            Row::action(TR.t("menu.save")).description(TR.f("menu.save_desc", &[("path", "mods\\viper_fps\\settings.toml")])),
            Row::action(TR.t("menu.reload")).description(TR.f("menu.reload_desc", &[("path", "mods\\viper_fps\\perf.xml")])),
            Row::action(TR.t("menu.restore")).description(TR.t("menu.restore_desc")),
        ],
        INSIGHTS => {
            let mut r: Vec<Row> = c.insights.iter().map(|i| Row::action(i.title.clone()).description(i.action.clone())).collect();
            if r.is_empty() {
                r.push(Row::action(TR.t("insights.none")).description(TR.t("insights.none_desc")));
            }
            r.push(Row::action(TR.t("insights.write")).description("mods\\viper_fps\\insights\\insights.txt"));
            r.push(Row::action(TR.t("insights.reset")).description(TR.t("insights.reset_desc")));
            r
        }
        STUTTER => vec![
            Row::toggle(TR.t("stutter.damper"), cfg.damper).description(TR.t("stutter.damper_desc")),
            Row::toggle(TR.t("stutter.speed_guard"), cfg.speed_guard).description(TR.t("stutter.speed_guard_desc")),
            Row::toggle(TR.t("stutter.smooth"), cfg.smooth).description(TR.t("stutter.smooth_desc")),
            Row::toggle(TR.t("stutter.safe_cull"), cfg.safe_cull).description(TR.t("stutter.safe_cull_desc")),
            Row::toggle(TR.t("stutter.adaptive"), cfg.adaptive_hitch).description(TR.t("stutter.adaptive_desc")),
            Row::action(TR.t("stutter.threshold")).detail(format!("{:.0} ms", cfg.spike_ms)),
            Row::action(TR.t("stutter.refresh")).detail(format!("{} ms", cfg.overlay_ms)).description(TR.t("stutter.refresh_desc")),
            Row::action(TR.t("stutter.status")).detail(TR.t(if c.damping(now) {
                "stutter.status_damping"
            } else if c.scale < 0.999 {
                "stutter.status_speed_guard"
            } else {
                "stutter.status_normal"
            })),
        ],
        TIER => TIERS
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let what = match i {
                    0 => "tier.desc_ultra",
                    1 => "tier.desc_high",
                    2 => "tier.desc_medium",
                    3 => "tier.desc_low",
                    _ => "tier.desc_potato",
                };
                Row::action(t.name).detail(if i == c.tier { TR.t("common.on") } else { String::new() }).description(TR.t(what))
            })
            .collect(),
        TARGET => TARGETS
            .iter()
            .map(|t| Row::action(format!("{t:.0} FPS")).detail(if *t == cfg.target_fps { TR.t("common.on") } else { String::new() }))
            .collect(),
        RANGE => vec![
            Row::action(TR.t("range.best")).detail(TIERS[cfg.best].name),
            Row::action(TR.t("range.worst")).detail(TIERS[cfg.worst].name),
        ],
        WORLD => vec![
            Row::action(TR.t("world.traffic")).detail(dens(cfg.ov.traffic)),
            Row::action(TR.t("world.parked")).detail(dens(cfg.ov.parked)),
            Row::toggle(TR.t("world.no_rain"), cfg.ov.no_rain || TIERS[c.tier].no_rain).description(TR.t("world.no_rain_desc")),
            Row::toggle(TR.t("world.clear_weather"), cfg.ov.clear_weather),
            Row::toggle(TR.t("world.keep_postfx"), cfg.ov.keep_postfx).description(TR.t("world.keep_postfx_desc")),
            Row::toggle(TR.t("world.culler"), c.cull_radius().is_some()).description(TR.t("world.culler_desc")),
            Row::action(TR.t("world.cull_radius")).detail(format!("{:.0} m", c.cull_radius().or(cfg.ov.cull_radius).unwrap_or(300.0))),
            Row::action(TR.t("world.cull_now")).detail(TR.f("common.total", &[("culled", &format!("{}", c.culled))])),
        ],
        BENCH => vec![
            Row::action(TR.f("bench.run", &[("seconds", "30")])),
            Row::action(TR.f("bench.run", &[("seconds", "60")])),
            Row::action(TR.f("bench.run", &[("seconds", "120")])),
            Row::action(TR.t("bench.stop")),
            Row::action(TR.t("bench.last"))
                .detail(c.last_bench.clone().unwrap_or_else(|| TR.t("common.none")))
                .description(TR.f("bench.last_desc", &[("path", "mods\\viper_fps\\bench")])),
        ],
        LAYOUT => vec![
            Row::action(TR.t("layout.right")),
            Row::action(TR.t("layout.left")),
            Row::action(TR.t("layout.down")),
            Row::action(TR.t("layout.up")),
            Row::action(TR.t("layout.bigger")).detail(format!("{:.2}x", cfg.scale)),
            Row::action(TR.t("layout.smaller")),
            Row::action(TR.t("layout.top_right")),
            Row::action(TR.t("layout.reset")),
        ],
        STATS => {
            let s = &c.summary;
            let d = |key: &str, v: String| Row::action(TR.t(key)).detail(v);
            vec![
                d("stats.average", format!("{:.1} fps  {:.2} ms", s.avg_fps, s.avg_ms)),
                d("stats.low1", format!("{:.1} fps", s.low1_fps)),
                d("stats.low01", format!("{:.1} fps", s.low01_fps)),
                d("stats.median_p99", format!("{:.2} / {:.2} ms", s.median_ms, s.p99_ms)),
                d("stats.min_max", format!("{:.2} / {:.1} ms", s.min_ms, s.max_ms)),
                d("stats.jitter", format!("{:.2} ms", s.jitter_ms)),
                d("stats.stutter", format!("{:.2}%", s.stutter_pct)),
                d("stats.samples", TR.f("stats.samples_value", &[("window", &format!("{}", s.samples)), ("total", &format!("{}", c.ring.total))])),
                d("stats.hitches", format!("{} (>{:.0} ms)", c.spike_total, cfg.spike_ms)),
                d(
                    "stats.pools",
                    TR.f(
                        "stats.pools_value",
                        &[("peds", &format!("{}", c.pools.0)), ("vehicles", &format!("{}", c.pools.1)), ("objects", &format!("{}", c.pools.2))],
                    ),
                ),
                d("stats.mod_cost", TR.f("stats.mod_cost_value", &[("ms", &format!("{:.2}", c.cost_last_us as f32 / 1000.0))])),
                d("stats.hitches_session", format!("{}", c.hitches_session)),
                d(
                    "stats.speed_turn",
                    TR.f("stats.speed_turn_value", &[("speed", &format!("{:.0}", c.ctx.speed * 3.6)), ("turn", &format!("{:.0}", c.ctx.cam_turn))]),
                ),
                d(
                    "stats.sessions_play",
                    TR.f(
                        "stats.sessions_play_value",
                        &[("sessions", &format!("{}", c.data.sessions)), ("minutes", &format!("{:.0}", c.data.play_ms as f32 / 60_000.0))],
                    ),
                ),
                d("stats.governor", match c.gov.banned_tier(now) {
                    Some(b) => TR.f("stats.governor_avoiding", &[("tier", TIERS[b].name)]),
                    None => TR.t(if cfg.auto { "common.on_lower" } else { "common.off_lower" }),
                }),
            ]
        }
        _ => Vec::new(),
    }
}

fn title(id: u32) -> String {
    let key = match id {
        MAIN => "menu.title",
        TIER => "menu.tier",
        TARGET => "menu.target",
        RANGE => "menu.range",
        WORLD => "menu.world",
        BENCH => "menu.bench",
        LAYOUT => "menu.layout",
        STATS => "menu.stats",
        INSIGHTS => "menu.insights",
        STUTTER => "menu.stutter",
        _ => return String::new(),
    };
    TR.t(key)
}

fn page(id: u32, c: &Core, now: u64) -> Page {
    Page::new(id, title(id), rows(id, c, now))
}

impl MenuHandler for FpsMenu {
    fn open(&mut self, g: &Game<'_>) -> Result<Page> {
        Ok(page(MAIN, &self.core.borrow(), g.now_ms()))
    }

    fn event(&mut self, g: &Game<'_>, menu: &mut Menu, event: Event) -> Result<()> {
        let now = g.now_ms();
        let mut c = self.core.borrow_mut();
        let (pid, row, on) = match event {
            Event::Selected { page, row } => (page, row, None),
            Event::Toggled { page, row, on } => (page, row, Some(on)),
            _ => return Ok(()),
        };
        let mut push = None;
        match (pid, row) {
            (MAIN, 0) => c.cfg.overlay = on.unwrap_or(!c.cfg.overlay),
            (MAIN, 1) => c.cfg.graph = on.unwrap_or(!c.cfg.graph),
            (MAIN, 2) => c.cfg.full = on.unwrap_or(!c.cfg.full),
            (MAIN, 3) => c.cfg.tips = on.unwrap_or(!c.cfg.tips),
            (MAIN, 4) => {
                let v = on.unwrap_or(!c.cfg.auto);
                c.set_auto(v);
            }
            (MAIN, 5) => push = Some(TARGET),
            (MAIN, 6) => push = Some(TIER),
            (MAIN, 7) => push = Some(RANGE),
            (MAIN, 8) => push = Some(WORLD),
            (MAIN, 9) => push = Some(STUTTER),
            (MAIN, 10) => {
                c.refresh_insights();
                push = Some(INSIGHTS);
            }
            (MAIN, 11) => push = Some(BENCH),
            (MAIN, 12) => push = Some(LAYOUT),
            (MAIN, 13) => push = Some(STATS),
            (MAIN, 14) => c.reset_stats(),
            (MAIN, 15) => {
                c.cfg.save(g)?;
                let _ = g.notify(&TR.t("msg.saved"));
            }
            (MAIN, 16) => {
                c.applied.reload(g)?;
                c.apply(g)?;
                let _ = g.notify(&TR.t("msg.reloaded"));
            }
            (MAIN, 17) => {
                c.restore_defaults(g);
                let _ = g.notify(&TR.t("msg.restored"));
            }

            (INSIGHTS, i) => {
                let n = c.insights.len().max(1);
                if i < c.insights.len() {
                    let a = c.insights[i].action.clone();
                    let _ = g.notify(&a);
                } else if i == n {
                    c.refresh_insights();
                    c.save_insights(g);
                    let _ = g.notify(&TR.f("msg.insights_written", &[("path", "mods\\viper_fps\\insights\\insights.txt")]));
                } else if i == n + 1 {
                    c.reset_insights(g);
                    let _ = g.notify(&TR.t("msg.insights_reset"));
                }
            }

            (STUTTER, 0) => c.cfg.damper = on.unwrap_or(!c.cfg.damper),
            (STUTTER, 1) => c.cfg.speed_guard = on.unwrap_or(!c.cfg.speed_guard),
            (STUTTER, 2) => c.cfg.smooth = on.unwrap_or(!c.cfg.smooth),
            (STUTTER, 3) => c.cfg.safe_cull = on.unwrap_or(!c.cfg.safe_cull),
            (STUTTER, 4) => c.cfg.adaptive_hitch = on.unwrap_or(!c.cfg.adaptive_hitch),
            (STUTTER, 5) => {
                let i = SPIKES.iter().position(|v| *v >= c.cfg.spike_ms).unwrap_or(0);
                c.cfg.spike_ms = SPIKES[(i + 1) % SPIKES.len()];
            }
            (STUTTER, 6) => {
                let i = REFRESH.iter().position(|v| *v >= c.cfg.overlay_ms).unwrap_or(0);
                c.cfg.overlay_ms = REFRESH[(i + 1) % REFRESH.len()];
            }

            (TIER, i) if i < TIERS.len() => c.set_tier(g, i, "menu")?,
            (TARGET, i) if i < TARGETS.len() => c.set_target(TARGETS[i]),
            (RANGE, 0) => {
                let b = (c.cfg.best + 1) % (c.cfg.worst + 1);
                let w = c.cfg.worst;
                c.set_range(b, w);
            }
            (RANGE, 1) => {
                let w = if c.cfg.worst >= tiers::WORST { c.cfg.best } else { c.cfg.worst + 1 };
                let b = c.cfg.best;
                c.set_range(b, w);
            }

            (WORLD, 0) => {
                c.cfg.ov.traffic = next_density(c.cfg.ov.traffic);
                c.apply(g)?;
            }
            (WORLD, 1) => {
                c.cfg.ov.parked = next_density(c.cfg.ov.parked);
                c.apply(g)?;
            }
            (WORLD, 2) => {
                c.cfg.ov.no_rain = on.unwrap_or(!c.cfg.ov.no_rain);
                c.apply(g)?;
            }
            (WORLD, 3) => {
                c.cfg.ov.clear_weather = on.unwrap_or(!c.cfg.ov.clear_weather);
                c.apply(g)?;
            }
            (WORLD, 4) => {
                c.cfg.ov.keep_postfx = on.unwrap_or(!c.cfg.ov.keep_postfx);
                c.apply(g)?;
            }
            (WORLD, 5) => c.cfg.ov.cull = Some(on.unwrap_or(c.cull_radius().is_none())),
            (WORLD, 6) => {
                let cur = c.cull_radius().or(c.cfg.ov.cull_radius).unwrap_or(300.0);
                let i = RADII.iter().position(|r| *r >= cur).unwrap_or(0);
                c.cfg.ov.cull_radius = Some(RADII[(i + 1) % RADII.len()]);
            }
            (WORLD, 7) => {
                let r = c.cull_radius().or(c.cfg.ov.cull_radius).unwrap_or(300.0);
                let (v, p) = c.cull(g, r, 64)?;
                let _ = g.notify(&crate::culled_text(v, p, r));
            }

            (BENCH, 0) => c.start_bench(g, 30),
            (BENCH, 1) => c.start_bench(g, 60),
            (BENCH, 2) => c.start_bench(g, 120),
            (BENCH, 3) => c.stop_bench(g),

            (LAYOUT, 0) => c.cfg.x += 40.0,
            (LAYOUT, 1) => c.cfg.x = (c.cfg.x - 40.0).max(0.0),
            (LAYOUT, 2) => c.cfg.y += 40.0,
            (LAYOUT, 3) => c.cfg.y = (c.cfg.y - 40.0).max(0.0),
            (LAYOUT, 4) => c.cfg.scale = (c.cfg.scale + 0.25).min(6.0),
            (LAYOUT, 5) => c.cfg.scale = (c.cfg.scale - 0.25).max(0.75),
            (LAYOUT, 6) => {
                c.cfg.x = 1920.0 - 380.0 * c.cfg.scale / 2.0;
                c.cfg.y = 18.0;
            }
            (LAYOUT, 7) => {
                c.cfg.x = 18.0;
                c.cfg.y = 18.0;
                c.cfg.scale = 2.0;
            }
            _ => {}
        }
        if let Some(id) = push {
            menu.push(page(id, &c, now));
            return Ok(());
        }
        if let Some(p) = menu.page_mut() {
            if p.id == pid {
                p.set_rows(rows(pid, &c, now));
            }
        }
        Ok(())
    }
}
