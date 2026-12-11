//! The framework's state and everything it does each hook call / tick. `lib.rs` wires it to
//! hotkeys and timers; `menu_ui.rs` drives it from the in-game menu.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use viper::{EntityKind, Game, Result, Vec3};

use crate::governor::{Decision, Governor};
use crate::insights::{self, Context, Data, Insight, Weather};
use crate::overlay::{Color, Frame, Line, Overlay};
use crate::stats::{self, Ema, FrameRing, Summary};
use crate::tiers::{self, Applied, Overrides, TIERS};

/// Player-facing settings (persisted in `mods\viper_fps\settings.toml`).
#[derive(Clone, Debug)]
pub struct Config {
    pub overlay: bool,
    pub graph: bool,
    pub full: bool,
    pub auto: bool,
    pub target_fps: f32,
    pub tier: usize,
    pub best: usize,
    pub worst: usize,
    pub ov: Overrides,
    pub spike_ms: f32,
    pub window: usize,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Top insight as a line on the overlay.
    pub tips: bool,
    /// Hitch damper: lower traffic for a while when hitches come in a burst.
    pub damper: bool,
    /// Lower traffic while driving fast (streaming pressure).
    pub speed_guard: bool,
    /// Fade post-FX on and off instead of popping.
    pub smooth: bool,
    /// Cull only what the camera can't see.
    pub safe_cull: bool,
    /// Count a frame as a hitch only if it is also far slower than the recent median.
    pub adaptive_hitch: bool,
    /// Overlay refresh period, ms.
    pub overlay_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            overlay: true,
            graph: true,
            full: true,
            auto: false,
            target_fps: 60.0,
            tier: 0,
            best: 0,
            worst: tiers::WORST,
            ov: Overrides::default(),
            spike_ms: 50.0,
            window: 900,
            x: 18.0,
            y: 18.0,
            scale: 2.0,
            tips: true,
            damper: true,
            speed_guard: true,
            smooth: true,
            safe_cull: true,
            adaptive_hitch: true,
            overlay_ms: 250,
        }
    }
}

fn opt_density(s: Option<String>) -> Option<f32> {
    let s = s?;
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("tier") || s.eq_ignore_ascii_case("auto") {
        return None;
    }
    s.parse::<f32>().ok().filter(|d| (0.0..=1.0).contains(d))
}

impl Config {
    pub fn load(g: &Game<'_>) -> Self {
        let s = g.settings();
        let d = Self::default();
        let tier_of = |k: &str, def: usize| s.get(k).and_then(|v| tiers::tier_index(&v)).unwrap_or(def);
        let mut c = Self {
            overlay: s.get_bool("overlay").unwrap_or(d.overlay),
            graph: s.get_bool("graph").unwrap_or(d.graph),
            full: s.get_bool("full_stats").unwrap_or(d.full),
            auto: s.get_bool("auto").unwrap_or(d.auto),
            target_fps: s.get_f32("target_fps").filter(|f| (10.0..=500.0).contains(f)).unwrap_or(d.target_fps),
            tier: tier_of("tier", d.tier),
            best: tier_of("auto_best", d.best),
            worst: tier_of("auto_lightest", d.worst),
            ov: Overrides {
                traffic: opt_density(s.get("traffic")),
                parked: opt_density(s.get("parked")),
                no_rain: s.get_bool("no_rain").unwrap_or(false),
                clear_weather: s.get_bool("clear_weather").unwrap_or(false),
                keep_postfx: s.get_bool("keep_postfx").unwrap_or(false),
                cull: s.get_bool("cull"),
                cull_radius: s.get_f32("cull_radius").filter(|r| (50.0..=2000.0).contains(r)),
            },
            spike_ms: s.get_f32("spike_ms").filter(|m| (10.0..=1000.0).contains(m)).unwrap_or(d.spike_ms),
            window: s.get_u64("window").map(|w| w as usize).filter(|w| (60..=20_000).contains(w)).unwrap_or(d.window),
            x: s.get_f32("overlay_x").unwrap_or(d.x),
            y: s.get_f32("overlay_y").unwrap_or(d.y),
            scale: s.get_f32("overlay_scale").filter(|v| (0.75..=6.0).contains(v)).unwrap_or(d.scale),
            tips: s.get_bool("tips").unwrap_or(d.tips),
            damper: s.get_bool("hitch_damper").unwrap_or(d.damper),
            speed_guard: s.get_bool("speed_guard").unwrap_or(d.speed_guard),
            smooth: s.get_bool("smooth_fades").unwrap_or(d.smooth),
            safe_cull: s.get_bool("safe_cull").unwrap_or(d.safe_cull),
            adaptive_hitch: s.get_bool("adaptive_hitch").unwrap_or(d.adaptive_hitch),
            overlay_ms: s.get_u64("overlay_ms").filter(|v| (100..=5000).contains(v)).unwrap_or(d.overlay_ms),
        };
        if c.best > c.worst {
            core::mem::swap(&mut c.best, &mut c.worst);
        }
        c
    }

    pub fn save(&self, g: &Game<'_>) -> Result<()> {
        let s = g.settings();
        let dens = |d: Option<f32>| d.map_or_else(|| "tier".to_string(), |v| format!("{v:.2}"));
        s.set("overlay", self.overlay)?;
        s.set("graph", self.graph)?;
        s.set("full_stats", self.full)?;
        s.set("auto", self.auto)?;
        s.set("target_fps", self.target_fps)?;
        s.set("tier", TIERS[self.tier].name)?;
        s.set("auto_best", TIERS[self.best].name)?;
        s.set("auto_lightest", TIERS[self.worst].name)?;
        s.set("traffic", dens(self.ov.traffic))?;
        s.set("parked", dens(self.ov.parked))?;
        s.set("no_rain", self.ov.no_rain)?;
        s.set("clear_weather", self.ov.clear_weather)?;
        s.set("keep_postfx", self.ov.keep_postfx)?;
        match self.ov.cull {
            Some(b) => s.set("cull", b)?,
            None => {
                s.remove("cull")?;
            }
        }
        if let Some(r) = self.ov.cull_radius {
            s.set("cull_radius", r)?;
        }
        s.set("spike_ms", self.spike_ms)?;
        s.set("window", self.window)?;
        s.set("overlay_x", self.x)?;
        s.set("overlay_y", self.y)?;
        s.set("overlay_scale", self.scale)?;
        s.set("tips", self.tips)?;
        s.set("hitch_damper", self.damper)?;
        s.set("speed_guard", self.speed_guard)?;
        s.set("smooth_fades", self.smooth)?;
        s.set("safe_cull", self.safe_cull)?;
        s.set("adaptive_hitch", self.adaptive_hitch)?;
        s.set("overlay_ms", self.overlay_ms)?;
        s.save()
    }
}

/// A benchmark run in progress.
pub struct Bench {
    pub started: u64,
    pub duration_ms: u64,
    pub frames: Vec<(u32, f32)>,
}

/// One hitch.
pub struct Spike {
    pub t: u64,
    pub ms: f32,
    pub pos: Vec3,
    pub peds: usize,
    pub vehicles: usize,
    pub objects: usize,
    pub tier: usize,
    pub ctx: Context,
}

pub const MAX_SPIKES: usize = 1000;

pub struct Core {
    pub cfg: Config,
    pub ring: FrameRing,
    pub short: FrameRing,
    pub ema: Ema,
    last_sig: (u32, u32),
    pub gov: Governor,
    pub tier: usize,
    pub applied: Applied,
    pub overlay: Option<Overlay>,
    overlay_shown: bool,
    pub bench: Option<Bench>,
    pub last_bench: Option<String>,
    pub spikes: Vec<Spike>,
    spikes_dirty: bool,
    last_spike: u64,
    pub spike_total: u64,
    pub pools: (usize, usize, usize),
    pub summary: Summary,
    last_eval: u64,
    last_pools: u64,
    last_reassert: u64,
    last_flush: u64,
    pub culled: u64,
    pub started: bool,
    // --- conditions, stutter control, insights ---
    pub ctx: Context,
    last_ctx: u64,
    last_cam_yaw: Option<(f32, u64)>,
    hitch_times: Vec<u64>,
    pub damp_until: u64,
    pub scale: f32,
    pub data: Data,
    pub insights: Vec<Insight>,
    last_insights: u64,
    last_save: u64,
    last_dwell: u64,
    last_draw: u64,
    /// The mod's own cost over the last second (µs) and the running count.
    pub cost_window_us: u64,
    pub cost_last_us: u64,
    cost_window_start: u64,
    pub hitches_session: u64,
}

impl Default for Core {
    fn default() -> Self {
        let cfg = Config::default();
        Self {
            ring: FrameRing::new(cfg.window),
            short: FrameRing::new(240),
            ema: Ema::default(),
            last_sig: (0, 0),
            gov: Governor::new(cfg.target_fps, cfg.best, cfg.worst),
            tier: cfg.tier,
            applied: Applied::default(),
            overlay: None,
            overlay_shown: false,
            bench: None,
            last_bench: None,
            spikes: Vec::new(),
            spikes_dirty: false,
            last_spike: 0,
            spike_total: 0,
            pools: (0, 0, 0),
            summary: Summary::default(),
            last_eval: 0,
            last_pools: 0,
            last_reassert: 0,
            last_flush: 0,
            culled: 0,
            started: false,
            ctx: Context::default(),
            last_ctx: 0,
            last_cam_yaw: None,
            hitch_times: Vec::new(),
            damp_until: 0,
            scale: 1.0,
            data: Data::default(),
            insights: Vec::new(),
            last_insights: 0,
            last_save: 0,
            last_dwell: 0,
            last_draw: 0,
            cost_window_us: 0,
            cost_last_us: 0,
            cost_window_start: 0,
            hitches_session: 0,
            cfg,
        }
    }
}

fn pool_counts(g: &Game<'_>) -> (usize, usize, usize) {
    let mut p = (0, 0, 0);
    for s in g.pool_stats() {
        match s.kind {
            EntityKind::Ped => p.0 = s.count,
            EntityKind::Vehicle => p.1 = s.count,
            EntityKind::Object => p.2 = s.count,
            _ => {}
        }
    }
    p
}

impl Core {
    // ---- life cycle --------------------------------------------------------------------------

    pub fn start(&mut self, g: &Game<'_>) -> Result<()> {
        self.cfg = Config::load(g);
        self.ring = FrameRing::new(self.cfg.window);
        self.gov = Governor::new(self.cfg.target_fps, self.cfg.best, self.cfg.worst);
        self.tier = self.cfg.tier.clamp(0, tiers::WORST);
        let mut ov = Overlay::new(g.now_ms());
        self.sync_layout(&mut ov);
        self.overlay = Some(ov);
        self.started = true;
        self.data = match g.read_mod_text("insights/data.txt") {
            Ok(t) => Data::from_text(&t),
            Err(_) => Data::default(),
        };
        self.data.sessions += 1;
        let now = g.now_ms();
        self.last_dwell = now;
        self.last_save = now;
        self.insights = insights::analyze(&self.data, self.cfg.target_fps, self.cfg.auto, self.tier);
        self.apply(g)?;
        viper::log!(
            "viper_fps: started (tier {}, auto {}, target {} fps, overlay {})",
            TIERS[self.tier].name,
            self.cfg.auto,
            self.cfg.target_fps,
            self.cfg.overlay
        );
        Ok(())
    }

    /// Undoes every change (hot reload, or "restore game defaults").
    pub fn shutdown(&mut self, g: &Game<'_>) {
        self.flush_spikes(g);
        self.save_insights(g);
        self.applied.restore(g);
        if let Some(o) = &mut self.overlay {
            o.release(g);
        }
        self.overlay_shown = false;
    }

    fn sync_layout(&self, o: &mut Overlay) {
        o.layout.x = self.cfg.x;
        o.layout.y = self.cfg.y;
        o.layout.scale = self.cfg.scale;
    }

    // ---- sampling ----------------------------------------------------------------------------

    /// One hook call: reads the last frame's time and records it.
    pub fn sample(&mut self, g: &Game<'_>) {
        let ms = viper::commands::frame_time(g) * 1000.0;
        let gt = viper::commands::game_timer(g);
        // The hook can run more than once per frame: the same game time and frame time is the
        // same frame.
        let sig = (gt, ms.to_bits());
        if sig == self.last_sig {
            return;
        }
        self.last_sig = sig;
        if !stats::plausible(ms) {
            return;
        }
        self.ring.push(ms);
        self.short.push(ms);
        self.ema.push(ms, 0.08);
        let now = g.now_ms();
        if let Some(b) = &mut self.bench {
            b.frames.push((now.saturating_sub(b.started) as u32, ms));
        }
        // A hitch: over the threshold and, when adaptive, well over this place's normal frame
        // (at 17 fps every frame is "slow"; only the spikes on top of that are hitches).
        let median = self.summary.median_ms;
        let hitch = ms >= self.cfg.spike_ms && (!self.cfg.adaptive_hitch || median <= 0.0 || ms >= median * 2.0) && self.ring.total > 120;
        if self.fade_active() {
            self.applied.step_fade(g);
        }
        self.data.record(ms, hitch, self.tier, &self.ctx);
        if hitch {
            self.hitches_session += 1;
            self.hitch_times.push(now);
            self.hitch_times.retain(|&t| now.saturating_sub(t) <= DAMP_WINDOW_MS);
            if self.cfg.damper && self.hitch_times.len() >= DAMP_HITCHES {
                if self.damp_until <= now {
                    viper::log!("viper_fps: hitch burst ({} in {} s): damping traffic", self.hitch_times.len(), DAMP_WINDOW_MS / 1000);
                }
                self.damp_until = now + DAMP_HOLD_MS;
            }
        }
        if hitch && now.saturating_sub(self.last_spike) >= 250 {
            self.last_spike = now;
            self.spike_total += 1;
            let pos = g.player().and_then(|p| p.position()).unwrap_or(Vec3::ZERO);
            let (peds, vehicles, objects) = pool_counts(g);
            if self.spikes.len() >= MAX_SPIKES {
                self.spikes.remove(0);
            }
            self.spikes.push(Spike { t: now, ms, pos, peds, vehicles, objects, tier: self.tier, ctx: self.ctx });
            self.spikes_dirty = true;
        }
    }

    // ---- tiers -------------------------------------------------------------------------------

    pub fn apply(&mut self, g: &Game<'_>) -> Result<()> {
        let t = TIERS[self.tier];
        self.applied.apply(g, &t, &self.cfg.ov, self.scale, self.cfg.smooth)
    }

    fn fade_active(&self) -> bool {
        self.applied.fade.is_some()
    }

    /// Whether the hitch damper is holding traffic down now.
    pub fn damping(&self, now: u64) -> bool {
        self.cfg.damper && now < self.damp_until
    }

    /// The density multiplier from the damper and the speed guard.
    fn want_scale(&self, now: u64) -> f32 {
        let mut s: f32 = 1.0;
        if self.damping(now) {
            s = s.min(DAMP_SCALE);
        }
        if self.cfg.speed_guard && self.ctx.valid && self.ctx.in_vehicle && self.ctx.speed >= insights::FAST_MS {
            s = s.min(SPEED_SCALE);
        }
        s
    }

    pub fn set_tier(&mut self, g: &Game<'_>, tier: usize, why: &str) -> Result<()> {
        let tier = tier.min(tiers::WORST);
        if tier == self.tier {
            return Ok(());
        }
        let from = self.tier;
        self.tier = tier;
        self.cfg.tier = tier;
        self.short.clear();
        self.gov.reset();
        self.apply(g)?;
        viper::log!("viper_fps: tier {} -> {} ({why})", TIERS[from].name, TIERS[tier].name);
        if !self.cfg.overlay {
            let reason = match why {
                "menu" => crate::TR.t("msg.reason_menu"),
                "hotkey" => crate::TR.t("msg.reason_hotkey"),
                "auto: below target" => crate::TR.t("msg.reason_below"),
                "auto: headroom" => crate::TR.t("msg.reason_headroom"),
                other => other.into(),
            };
            let _ = g.notify(&crate::TR.f("msg.tier_changed", &[("tier", TIERS[tier].name), ("reason", &reason)]));
        }
        Ok(())
    }

    pub fn set_auto(&mut self, on: bool) {
        self.cfg.auto = on;
        self.gov = Governor::new(self.cfg.target_fps, self.cfg.best, self.cfg.worst);
    }

    pub fn set_target(&mut self, fps: f32) {
        self.cfg.target_fps = fps;
        self.gov.target_fps = fps;
        self.gov.reset();
    }

    pub fn set_range(&mut self, best: usize, worst: usize) {
        self.cfg.best = best.min(worst);
        self.cfg.worst = worst.max(best);
        self.gov.best_tier = self.cfg.best;
        self.gov.worst_tier = self.cfg.worst;
    }

    pub fn reset_stats(&mut self) {
        self.ring.clear();
        self.short.clear();
        self.ema.reset();
        self.summary = Summary::default();
    }

    /// Back to the game's own settings: tier ULTRA, no overrides, governor off.
    pub fn restore_defaults(&mut self, g: &Game<'_>) {
        self.cfg.auto = false;
        self.cfg.ov = Overrides::default();
        self.tier = 0;
        self.cfg.tier = 0;
        self.scale = 1.0;
        self.damp_until = 0;
        self.applied.restore(g);
    }

    // ---- conditions --------------------------------------------------------------------------

    /// Refreshes what the player is doing (for insights, speed guard and safe culling).
    fn refresh_context(&mut self, g: &Game<'_>, now: u64) {
        let Ok(me) = g.player() else {
            self.ctx.valid = false;
            return;
        };
        let pos = me.position().unwrap_or(Vec3::ZERO);
        let ride = me.vehicle().ok().flatten();
        let speed = match &ride {
            Some(v) => v.entity().speed().unwrap_or(0.0),
            None => me.entity().speed().unwrap_or(0.0),
        };
        let cam = g.gameplay_camera();
        let yaw = cam.rotation.yaw;
        let turn = match self.last_cam_yaw {
            Some((y0, t0)) if now > t0 => {
                let mut d = yaw - y0;
                while d > core::f32::consts::PI {
                    d -= core::f32::consts::TAU;
                }
                while d < -core::f32::consts::PI {
                    d += core::f32::consts::TAU;
                }
                d.abs().to_degrees() * 1000.0 / (now - t0) as f32
            }
            _ => 0.0,
        };
        self.last_cam_yaw = Some((yaw, now));
        let ws = g.weather_state();
        let wx = if ws.blend >= 0.5 { ws.to } else { ws.from };
        let (h, _, _) = g.clock_time();
        let (peds, vehicles, objects) = self.pools;
        self.ctx = Context {
            vehicles,
            peds,
            objects,
            weather: Weather::from_hash(wx),
            in_vehicle: ride.is_some(),
            speed,
            cam_turn: turn,
            night: !(6..20).contains(&h),
            interior: me.entity().interior().ok().flatten().is_some(),
            damping: self.damping(now),
            x: pos.x,
            y: pos.y,
            valid: true,
        };
    }

    // ---- insights ----------------------------------------------------------------------------

    pub fn refresh_insights(&mut self) {
        self.insights = insights::analyze(&self.data, self.cfg.target_fps, self.cfg.auto, self.tier);
    }

    pub fn save_insights(&mut self, g: &Game<'_>) {
        if let Err(e) = g.write_mod_file("insights/data.txt", self.data.to_text().as_bytes()) {
            viper::log!("viper_fps: can't save insights: {e}");
            return;
        }
        let r = insights::report(&self.data, self.cfg.target_fps, self.cfg.auto, self.tier);
        let _ = g.write_mod_file("insights/insights.txt", r.as_bytes());
    }

    pub fn reset_insights(&mut self, g: &Game<'_>) {
        self.data = Data { sessions: 1, ..Data::default() };
        self.refresh_insights();
        self.save_insights(g);
    }

    /// Adds `us` microseconds to the mod's measured cost.
    pub fn cost(&mut self, us: u64) {
        self.cost_window_us += us;
        self.data.cost_us += us;
    }

    // ---- the tick (about 4x a second) --------------------------------------------------------

    pub fn tick(&mut self, g: &Game<'_>) {
        let now = g.now_ms();
        self.summary = self.ring.summary();
        self.data.cost_ticks += 1;

        if now.saturating_sub(self.last_pools) >= 1000 {
            self.last_pools = now;
            self.pools = pool_counts(g);
        }
        if now.saturating_sub(self.last_ctx) >= 500 {
            self.last_ctx = now;
            self.refresh_context(g, now);
        }
        if now.saturating_sub(self.cost_window_start) >= 1000 {
            self.cost_window_start = now;
            self.cost_last_us = core::mem::take(&mut self.cost_window_us);
        }

        // Damper and speed guard: scale densities while needed.
        let want = self.want_scale(now);
        if (want - self.scale).abs() > 0.01 {
            let was = self.scale;
            self.scale = want;
            if self.apply(g).is_ok() {
                viper::log!("viper_fps: density scale {was:.2} -> {want:.2}");
            }
        }

        // Time in tier.
        let dt = now.saturating_sub(self.last_dwell).min(5000);
        self.last_dwell = now;
        self.data.dwell(self.tier, dt, self.cfg.auto);

        if now.saturating_sub(self.last_insights) >= 10_000 {
            self.last_insights = now;
            self.refresh_insights();
        }
        if now.saturating_sub(self.last_save) >= 60_000 {
            self.last_save = now;
            self.save_insights(g);
        }

        if self.cfg.auto && self.bench.is_none() && now.saturating_sub(self.last_eval) >= 1000 {
            self.last_eval = now;
            if self.short.len() >= 30 {
                let s = self.short.summary();
                match self.gov.evaluate(now, s.avg_fps, s.low1_fps, self.tier) {
                    Decision::Lighter => {
                        let _ = self.set_tier(g, self.tier + 1, "auto: below target");
                    }
                    Decision::Prettier => {
                        let _ = self.set_tier(g, self.tier.saturating_sub(1), "auto: headroom");
                    }
                    Decision::Hold => {}
                }
            }
        }

        if now.saturating_sub(self.last_reassert) >= 5000 {
            self.last_reassert = now;
            self.applied.reassert(g);
        }

        if let Some(b) = &self.bench {
            if now.saturating_sub(b.started) >= b.duration_ms {
                self.finish_bench(g);
            }
        }

        if self.spikes_dirty && now.saturating_sub(self.last_flush) >= 30_000 {
            self.last_flush = now;
            self.flush_spikes(g);
        }

        if now.saturating_sub(self.last_draw) >= self.cfg.overlay_ms {
            self.last_draw = now;
            self.draw(g, now);
        } else if !self.cfg.overlay {
            self.draw(g, now);
        }
    }

    // ---- overlay -----------------------------------------------------------------------------

    fn fps_color(&self, fps: f32) -> Color {
        let t = self.cfg.target_fps;
        if fps >= t * 0.95 {
            Color::Green
        } else if fps >= t * 0.75 {
            Color::Yellow
        } else {
            Color::Red
        }
    }

    pub fn lines(&self, now: u64) -> Vec<Line> {
        let w = |s: String| (Color::White, s);
        let k = |s: String| (Color::Grey, s);
        let s = &self.summary;
        let ms_now = self.ema.get().unwrap_or(0.0);
        let fps_now = if ms_now > 0.0 { 1000.0 / ms_now } else { 0.0 };
        let mut lines: Vec<Line> = Vec::new();
        lines.push(alloc::vec![
            (self.fps_color(fps_now), format!("{fps_now:.0}")),
            w(" FPS ".into()),
            (self.fps_color(fps_now), format!("{ms_now:.1}")),
            k(" MS".into()),
        ]);
        lines.push(alloc::vec![
            k("AVG ".into()),
            (self.fps_color(s.avg_fps), format!("{:.1}", s.avg_fps)),
            k("  1% ".into()),
            (self.fps_color(s.low1_fps), format!("{:.1}", s.low1_fps)),
            k("  0.1% ".into()),
            (self.fps_color(s.low01_fps), format!("{:.1}", s.low01_fps)),
        ]);
        if self.cfg.full {
            lines.push(alloc::vec![k(format!(
                "MED {:.1}  P99 {:.1}  MAX {:.0}  JIT {:.1}",
                s.median_ms, s.p99_ms, s.max_ms, s.jitter_ms
            ))]);
            lines.push(alloc::vec![
                k("STUTTER ".into()),
                (if s.stutter_pct < 1.0 { Color::Green } else if s.stutter_pct < 3.0 { Color::Yellow } else { Color::Red }, format!("{:.1}%", s.stutter_pct)),
                k(format!("  HITCHES {}", self.spike_total)),
            ]);
        }
        let mut tier = alloc::vec![k("TIER ".into()), w(TIERS[self.tier].name.into())];
        if self.damping(now) {
            tier.push((Color::Yellow, String::from("  DAMP")));
        } else if self.scale < 0.999 {
            tier.push((Color::Yellow, String::from("  GUARD")));
        }
        if self.cfg.auto {
            tier.push(k(format!("  AUTO {:.0}", self.cfg.target_fps)));
            if let Some(b) = self.gov.banned_tier(now) {
                tier.push(k(format!(" (NO {})", TIERS[b].name)));
            }
        } else {
            tier.push(k(format!("  TARGET {:.0}", self.cfg.target_fps)));
        }
        lines.push(tier);
        if self.cfg.full {
            lines.push(alloc::vec![k(format!(
                "PED {}  VEH {}  OBJ {}  MOD {:.2} MS/S",
                self.pools.0,
                self.pools.1,
                self.pools.2,
                self.cost_last_us as f32 / 1000.0
            ))]);
        }
        if self.cfg.tips {
            if let Some(i) = self.insights.first() {
                lines.push(alloc::vec![(Color::Yellow, String::from("TIP ")), w(i.title.clone())]);
            }
        }
        if let Some(b) = &self.bench {
            let left = b.duration_ms.saturating_sub(now.saturating_sub(b.started)) / 1000;
            lines.push(alloc::vec![(Color::Yellow, format!("BENCHMARK {left}S  {} FRAMES", b.frames.len()))]);
        }
        lines
    }

    fn draw(&mut self, g: &Game<'_>, now: u64) {
        if !self.cfg.overlay {
            if self.overlay_shown {
                if let Some(o) = &mut self.overlay {
                    o.hide(g);
                }
                self.overlay_shown = false;
            }
            return;
        }
        let lines = self.lines(now);
        let target_ms = 1000.0 / self.cfg.target_fps.max(1.0);
        let graph = if self.cfg.graph { Some((self.ring.recent(160), target_ms)) } else { None };
        let frame = Frame { lines, graph };
        let (x, y, scale) = (self.cfg.x, self.cfg.y, self.cfg.scale);
        let Some(o) = &mut self.overlay else { return };
        o.layout.x = x;
        o.layout.y = y;
        o.layout.scale = scale;
        match o.draw(g, &frame) {
            Ok(()) => self.overlay_shown = true,
            Err(viper::Error::NotReady) => {}
            Err(e) => {
                viper::log!("viper_fps: overlay off: {e}");
                self.cfg.overlay = false;
            }
        }
    }

    // ---- benchmark ---------------------------------------------------------------------------

    pub fn start_bench(&mut self, g: &Game<'_>, seconds: u64) {
        self.bench = Some(Bench { started: g.now_ms(), duration_ms: seconds * 1000, frames: Vec::with_capacity(4096) });
        let _ = g.notify(&crate::TR.f("msg.bench_start", &[("seconds", &format!("{seconds}"))]));
        viper::log!("viper_fps: benchmark started ({seconds} s, tier {})", TIERS[self.tier].name);
    }

    pub fn stop_bench(&mut self, g: &Game<'_>) {
        if self.bench.is_some() {
            self.finish_bench(g);
        }
    }

    fn finish_bench(&mut self, g: &Game<'_>) {
        let Some(b) = self.bench.take() else { return };
        let ms: Vec<f32> = b.frames.iter().map(|f| f.1).collect();
        let s = stats::summarize(&ms);
        let n = g.store().get_i64("bench_count").unwrap_or(0) + 1;
        let _ = g.store().set("bench_count", n);
        let _ = g.store().save();
        let secs = b.frames.last().map_or(0, |f| f.0) / 1000;
        let line = format!(
            "#{n:03}  tier {}  target {:.0}  {}s  samples {}  avg {:.1} fps  1% {:.1}  0.1% {:.1}  med {:.2} ms  p99 {:.2} ms  max {:.1} ms  jitter {:.2} ms  stutter {:.2}%",
            TIERS[self.tier].name, self.cfg.target_fps, secs, s.samples, s.avg_fps, s.low1_fps, s.low01_fps,
            s.median_ms, s.p99_ms, s.max_ms, s.jitter_ms, s.stutter_pct
        );
        let mut csv = String::from("t_ms,frame_ms\n");
        for (t, f) in &b.frames {
            csv += &format!("{t},{f:.3}\n");
        }
        let file = format!("bench/bench_{n:03}.csv");
        if let Err(e) = g.write_mod_file(&file, csv.as_bytes()) {
            viper::log!("viper_fps: can't write {file}: {e}");
        }
        let mut all = g.read_mod_text("bench/results.txt").unwrap_or_default();
        all += &line;
        all.push('\n');
        let _ = g.write_mod_file("bench/results.txt", all.as_bytes());
        viper::log!("viper_fps: benchmark {line}");
        let result = crate::TR.f(
            "msg.bench_result",
            &[("avg", &format!("{:.1}", s.avg_fps)), ("low1", &format!("{:.1}", s.low1_fps)), ("low01", &format!("{:.1}", s.low01_fps))],
        );
        let _ = g.big_message(&crate::TR.t("msg.bench_done"), &result, 6.0);
        self.last_bench = Some(format!("{:.1} / {:.1} / {:.1}", s.avg_fps, s.low1_fps, s.low01_fps));
        self.data.add_bench(insights::Bench { tier: self.tier, avg: s.avg_fps, low1: s.low1_fps, low01: s.low01_fps });
        self.refresh_insights();
    }

    // ---- hitches -----------------------------------------------------------------------------

    pub fn flush_spikes(&mut self, g: &Game<'_>) {
        if !self.spikes_dirty {
            return;
        }
        self.spikes_dirty = false;
        let mut csv = String::from("t_ms,frame_ms,x,y,z,peds,vehicles,objects,tier,speed,in_vehicle,cam_turn_deg_s,weather,damping\n");
        for s in &self.spikes {
            csv += &format!(
                "{},{:.2},{:.1},{:.1},{:.1},{},{},{},{},{:.1},{},{:.0},{:?},{}\n",
                s.t, s.ms, s.pos.x, s.pos.y, s.pos.z, s.peds, s.vehicles, s.objects, TIERS[s.tier].name,
                s.ctx.speed, s.ctx.in_vehicle, s.ctx.cam_turn, s.ctx.weather, s.ctx.damping
            );
        }
        if let Err(e) = g.write_mod_file("hitches.csv", csv.as_bytes()) {
            viper::log!("viper_fps: can't write hitches.csv: {e}");
        }
    }

    // ---- ambient culling ---------------------------------------------------------------------

    pub fn cull_radius(&self) -> Option<f32> {
        let tier = TIERS[self.tier].cull_radius;
        let on = self.cfg.ov.cull.unwrap_or(tier.is_some());
        if !on {
            return None;
        }
        Some(self.cfg.ov.cull_radius.or(tier).unwrap_or(300.0))
    }

    /// Removes up to `max` ambient vehicles and `max` ambient peds further than `radius` m from
    /// the player. Mission, player and occupied-by-non-ambient entities are refused by VIper itself.
    /// With safe culling, only what the camera can't see goes (behind it, or very far): nothing
    /// vanishes in view, which is what reads as flicker.
    pub fn cull(&mut self, g: &Game<'_>, radius: f32, max: usize) -> Result<(usize, usize)> {
        let here = g.player()?.position()?;
        let cam = g.rendered_camera();
        let fwd = viper::__private::rt::math::look_direction(cam.rotation);
        let safe = self.cfg.safe_cull;
        let unseen = |p: Vec3| -> bool {
            if !safe {
                return true;
            }
            let d = p - cam.position;
            let dist = d.length();
            if dist > radius * 1.6 {
                return true; // beyond where it draws as more than a few pixels
            }
            dist > 1.0 && (d.x * fwd.x + d.y * fwd.y + d.z * fwd.z) / dist < 0.1 // behind the camera
        };
        let mut v_done = 0;
        for v in g.vehicles() {
            if v_done >= max {
                break;
            }
            let e = v.entity();
            let Ok(p) = e.position() else { continue };
            if p.distance(here) > radius && unseen(p) && e.is_ambient().unwrap_or(false) && e.delete().is_ok() {
                v_done += 1;
            }
        }
        let mut p_done = 0;
        for ped in g.peds() {
            if p_done >= max {
                break;
            }
            let e = ped.entity();
            let Ok(p) = e.position() else { continue };
            if p.distance(here) > radius && unseen(p) && e.is_ambient().unwrap_or(false) && e.delete().is_ok() {
                p_done += 1;
            }
        }
        self.culled += (v_done + p_done) as u64;
        Ok((v_done, p_done))
    }
}

/// Hitches within this window that start the damper ...
pub const DAMP_WINDOW_MS: u64 = 6_000;
pub const DAMP_HITCHES: usize = 3;
/// ... which then holds for this long after the last one ...
pub const DAMP_HOLD_MS: u64 = 25_000;
/// ... at this share of normal traffic.
pub const DAMP_SCALE: f32 = 0.55;
/// Traffic share while driving fast (speed guard).
pub const SPEED_SCALE: f32 = 0.7;
