//! Insights: long-term performance data across play sessions, and advice drawn from it.
//!
//! Every sampled frame is filed under the quality tier and under each condition it happened in
//! (traffic level, crowd level, weather, moving on foot / driving / driving fast, turning the
//! camera fast, night, inside an interior, hitch damper on) and under a 200 m map cell. Comparing
//! the same frame times across conditions shows what actually costs frames on this machine.
//!
//! Data persists in `mods\viper_fps\insights\data.txt`; the advice is written to
//! `mods\viper_fps\insights\insights.txt` and shown in the menu (and as a tip on the overlay).
//! Pure logic, unit-tested on the host.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::stats::sqrt;
use crate::tiers::TIERS;

// ---- frame-time histogram ------------------------------------------------------------------

/// 1 ms bins to 50 ms, 5 ms to 100 ms, 25 ms to 500 ms, then one overflow bin.
pub const BINS: usize = 77;

pub fn bin_of(ms: f32) -> usize {
    if ms < 50.0 {
        (ms.max(0.0)) as usize
    } else if ms < 100.0 {
        50 + ((ms - 50.0) / 5.0) as usize
    } else if ms < 500.0 {
        60 + ((ms - 100.0) / 25.0) as usize
    } else {
        BINS - 1
    }
}

/// A representative frame time for a bin.
pub fn bin_mid(b: usize) -> f32 {
    match b {
        0..=49 => b as f32 + 0.5,
        50..=59 => 50.0 + (b - 50) as f32 * 5.0 + 2.5,
        60..=75 => 100.0 + (b - 60) as f32 * 25.0 + 12.5,
        _ => 600.0,
    }
}

/// Frames, their summed and squared time, and hitches.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Acc {
    pub frames: u64,
    pub sum: f64,
    pub sumsq: f64,
    pub hitches: u64,
}

impl Acc {
    pub fn add(&mut self, ms: f32, hitch: bool) {
        self.frames += 1;
        self.sum += ms as f64;
        self.sumsq += (ms as f64) * (ms as f64);
        if hitch {
            self.hitches += 1;
        }
    }
    pub fn avg_ms(&self) -> f32 {
        if self.frames == 0 { 0.0 } else { (self.sum / self.frames as f64) as f32 }
    }
    pub fn fps(&self) -> f32 {
        let a = self.avg_ms();
        if a > 0.0 { 1000.0 / a } else { 0.0 }
    }
    pub fn jitter(&self) -> f32 {
        if self.frames == 0 {
            return 0.0;
        }
        let n = self.frames as f64;
        let m = self.sum / n;
        sqrt(((self.sumsq / n) - m * m).max(0.0) as f32)
    }
    /// Hitches per 1000 frames.
    pub fn hitch_rate(&self) -> f32 {
        if self.frames == 0 { 0.0 } else { self.hitches as f32 * 1000.0 / self.frames as f32 }
    }
    /// Hitches per minute of play.
    pub fn hitches_per_min(&self) -> f32 {
        if self.sum <= 0.0 { 0.0 } else { (self.hitches as f64 * 60_000.0 / self.sum) as f32 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TierData {
    pub acc: Acc,
    pub bins: [u32; BINS],
    /// Time spent in this tier (ms), whatever chose it.
    pub dwell_ms: u64,
    /// Time spent here while auto-tune was on.
    pub auto_ms: u64,
}

impl Default for TierData {
    fn default() -> Self {
        Self { acc: Acc::default(), bins: [0; BINS], dwell_ms: 0, auto_ms: 0 }
    }
}

impl TierData {
    /// FPS of the slowest `share` of frames, from the histogram.
    pub fn low_fps(&self, share: f32) -> f32 {
        let total: u64 = self.bins.iter().map(|&c| c as u64).sum();
        if total == 0 {
            return 0.0;
        }
        let want = ((total as f32 * share) as u64).max(1);
        let (mut got, mut sum) = (0u64, 0f64);
        for b in (0..BINS).rev() {
            let c = self.bins[b] as u64;
            if c == 0 {
                continue;
            }
            let take = c.min(want - got);
            got += take;
            sum += take as f64 * bin_mid(b) as f64;
            if got >= want {
                break;
            }
        }
        let ms = (sum / got as f64) as f32;
        if ms > 0.0 { 1000.0 / ms } else { 0.0 }
    }
}

// ---- conditions ----------------------------------------------------------------------------

/// What was going on when a frame was drawn (refreshed a few times a second).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    pub vehicles: usize,
    pub peds: usize,
    pub objects: usize,
    pub weather: Weather,
    pub in_vehicle: bool,
    /// m/s.
    pub speed: f32,
    /// Camera turn rate, degrees per second.
    pub cam_turn: f32,
    pub night: bool,
    pub interior: bool,
    pub damping: bool,
    pub x: f32,
    pub y: f32,
    pub valid: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weather {
    #[default]
    Clear,
    Cloud,
    Rain,
    Storm,
    Fog,
    Other,
}

impl Weather {
    pub fn from_hash(h: u32) -> Self {
        use viper::weather as w;
        match h {
            w::SUNNY | w::CLEAR => Weather::Clear,
            w::CLOUDS | w::OVERCAST | w::DARK_OVERCAST => Weather::Cloud,
            w::DRIZZLE | w::SHOWER | w::RAIN => Weather::Rain,
            w::THUNDER | w::THUNDERSTORM | w::HURRICANE | w::HAIL => Weather::Storm,
            w::MISTY | w::FOG => Weather::Fog,
            _ => Weather::Other,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Weather::Clear => "wx_clear",
            Weather::Cloud => "wx_cloud",
            Weather::Rain => "wx_rain",
            Weather::Storm => "wx_storm",
            Weather::Fog => "wx_fog",
            Weather::Other => "wx_other",
        }
    }
}

pub const FAST_MS: f32 = 25.0; // ~90 km/h
pub const TURN_DEG_S: f32 = 90.0;

fn bin4(n: usize, step: usize) -> usize {
    (n / step).min(3)
}

/// The condition keys a frame is filed under.
pub fn context_keys(c: &Context) -> Vec<String> {
    let mut k = Vec::with_capacity(9);
    k.push(format!("veh{}", bin4(c.vehicles, 100)));
    k.push(format!("ped{}", bin4(c.peds, 50)));
    k.push(format!("obj{}", bin4(c.objects, 2000)));
    k.push(c.weather.key().to_string());
    k.push(String::from(if !c.in_vehicle {
        if c.speed < 1.0 { "mv_still" } else { "mv_foot" }
    } else if c.speed < FAST_MS {
        "mv_drive"
    } else {
        "mv_fast"
    }));
    k.push(String::from(if c.cam_turn >= TURN_DEG_S { "cam_turn" } else { "cam_calm" }));
    k.push(String::from(if c.night { "night" } else { "day" }));
    k.push(String::from(if c.interior { "inside" } else { "outside" }));
    k.push(String::from(if c.damping { "damp_on" } else { "damp_off" }));
    k
}

pub const CELL_M: f32 = 200.0;
const MAX_CELLS: usize = 4000;

fn floor_div(v: f32, d: f32) -> i32 {
    let q = v / d;
    let t = q as i32;
    if (t as f32) > q { t - 1 } else { t }
}

pub fn cell_of(x: f32, y: f32) -> (i32, i32) {
    (floor_div(x, CELL_M), floor_div(y, CELL_M))
}

// ---- the data ------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bench {
    pub tier: usize,
    pub avg: f32,
    pub low1: f32,
    pub low01: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Data {
    pub sessions: u64,
    pub play_ms: u64,
    pub tiers: [TierData; 5],
    pub ctx: BTreeMap<String, Acc>,
    pub cells: BTreeMap<(i32, i32), Acc>,
    pub benches: Vec<Bench>,
    /// The mod's own cost: ticks measured and their total microseconds.
    pub cost_ticks: u64,
    pub cost_us: u64,
    pub all: Acc,
}

impl Data {
    pub fn record(&mut self, ms: f32, hitch: bool, tier: usize, c: &Context) {
        let tier = tier.min(TIERS.len() - 1);
        let t = &mut self.tiers[tier];
        t.acc.add(ms, hitch);
        t.bins[bin_of(ms)] = t.bins[bin_of(ms)].saturating_add(1);
        self.all.add(ms, hitch);
        if !c.valid {
            return;
        }
        for k in context_keys(c) {
            self.ctx.entry(k).or_default().add(ms, hitch);
        }
        let cell = cell_of(c.x, c.y);
        if self.cells.len() >= MAX_CELLS && !self.cells.contains_key(&cell) {
            self.prune_cells();
        }
        self.cells.entry(cell).or_default().add(ms, hitch);
    }

    /// Drops the least-visited quarter of map cells.
    fn prune_cells(&mut self) {
        let mut counts: Vec<u64> = self.cells.values().map(|a| a.frames).collect();
        counts.sort_unstable();
        let cut = counts[counts.len() / 4];
        self.cells.retain(|_, a| a.frames > cut);
    }

    pub fn dwell(&mut self, tier: usize, ms: u64, auto: bool) {
        let t = &mut self.tiers[tier.min(TIERS.len() - 1)];
        t.dwell_ms += ms;
        if auto {
            t.auto_ms += ms;
        }
        self.play_ms += ms;
    }

    pub fn add_bench(&mut self, b: Bench) {
        if self.benches.len() >= 50 {
            self.benches.remove(0);
        }
        self.benches.push(b);
    }

    pub fn get(&self, k: &str) -> Acc {
        self.ctx.get(k).copied().unwrap_or_default()
    }

    // ---- persistence (plain text, one record per line) ----

    pub fn to_text(&self) -> String {
        let mut s = String::from("v 1\n");
        s += &format!("sess {} {}\n", self.sessions, self.play_ms);
        s += &format!("cost {} {}\n", self.cost_ticks, self.cost_us);
        for (i, t) in self.tiers.iter().enumerate() {
            let bins: Vec<String> = t.bins.iter().map(|b| b.to_string()).collect();
            s += &format!(
                "tier {i} {} {} {} {:.3} {:.3} {} {}\n",
                t.dwell_ms, t.auto_ms, t.acc.frames, t.acc.sum, t.acc.sumsq, t.acc.hitches, bins.join(",")
            );
        }
        for (k, a) in &self.ctx {
            s += &format!("ctx {k} {} {:.3} {:.3} {}\n", a.frames, a.sum, a.sumsq, a.hitches);
        }
        for ((x, y), a) in &self.cells {
            s += &format!("cell {x} {y} {} {:.3} {}\n", a.frames, a.sum, a.hitches);
        }
        for b in &self.benches {
            s += &format!("bench {} {:.2} {:.2} {:.2}\n", b.tier, b.avg, b.low1, b.low01);
        }
        s
    }

    pub fn from_text(text: &str) -> Self {
        let mut d = Data::default();
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            let u = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let fl = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let i32_ = |i: usize| f.get(i).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
            match f.first().copied() {
                Some("sess") => {
                    d.sessions = u(1);
                    d.play_ms = u(2);
                }
                Some("cost") => {
                    d.cost_ticks = u(1);
                    d.cost_us = u(2);
                }
                Some("tier") => {
                    let i = u(1) as usize;
                    if i < TIERS.len() {
                        let t = &mut d.tiers[i];
                        t.dwell_ms = u(2);
                        t.auto_ms = u(3);
                        t.acc = Acc { frames: u(4), sum: fl(5), sumsq: fl(6), hitches: u(7) };
                        if let Some(b) = f.get(8) {
                            for (j, v) in b.split(',').enumerate().take(BINS) {
                                t.bins[j] = v.parse().unwrap_or(0);
                            }
                        }
                    }
                }
                Some("ctx") if f.len() >= 6 => {
                    d.ctx.insert(f[1].to_string(), Acc { frames: u(2), sum: fl(3), sumsq: fl(4), hitches: u(5) });
                }
                Some("cell") if f.len() >= 6 => {
                    d.cells.insert((i32_(1), i32_(2)), Acc { frames: u(3), sum: fl(4), sumsq: 0.0, hitches: u(5) });
                }
                Some("bench") if f.len() >= 5 => d.benches.push(Bench {
                    tier: (u(1) as usize).min(TIERS.len() - 1),
                    avg: fl(2) as f32,
                    low1: fl(3) as f32,
                    low01: fl(4) as f32,
                }),
                _ => {}
            }
        }
        // The overall accumulator is the sum of the tiers.
        for t in &d.tiers {
            d.all.frames += t.acc.frames;
            d.all.sum += t.acc.sum;
            d.all.sumsq += t.acc.sumsq;
            d.all.hitches += t.acc.hitches;
        }
        d
    }
}

// ---- analysis ------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Insight {
    /// Higher shows first.
    pub score: f32,
    /// Short, upper-case-safe, fits the overlay.
    pub title: String,
    /// What to do about it, in the player's language.
    pub action: String,
    /// The same in English, for the report file.
    pub action_en: String,
}

/// A text in the player's language and in English (the report file stays English).
#[derive(Clone, Debug, PartialEq)]
struct Tx {
    loc: String,
    en: String,
}

/// A number or other text that is the same in every language.
fn lit(s: String) -> Tx {
    Tx { loc: s.clone(), en: s }
}

/// The text for `key` with its placeholders filled, both ways.
fn tx(key: &str, args: &[(&str, &Tx)]) -> Tx {
    let loc: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.loc.as_str())).collect();
    let en: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.en.as_str())).collect();
    let en_text = crate::TR.lookup_in("en", key).unwrap_or_else(|| key.to_string());
    Tx { loc: crate::TR.f(key, &loc), en: viper::i18n::fill(&en_text, &en) }
}

fn f1(v: f32) -> Tx {
    lit(format!("{v:.1}"))
}

/// Frames needed on each side of a comparison before it is trusted.
pub const MIN_FRAMES: u64 = 600;

fn pct(a: f32) -> i32 {
    (a * 100.0 + if a >= 0.0 { 0.5 } else { -0.5 }) as i32
}

fn round5(v: f32) -> f32 {
    ((v / 5.0) as i32) as f32 * 5.0
}

/// Compares condition `bad` with `good`: (fps cost share, hitch-rate ratio), when both have data.
fn compare(d: &Data, bad: &str, good: &str) -> Option<(f32, f32, Acc, Acc)> {
    let (b, g) = (d.get(bad), d.get(good));
    if b.frames < MIN_FRAMES || g.frames < MIN_FRAMES {
        return None;
    }
    let cost = 1.0 - b.fps() / g.fps().max(0.01);
    let hr = if g.hitch_rate() > 0.05 { b.hitch_rate() / g.hitch_rate() } else if b.hitch_rate() > 0.5 { 10.0 } else { 1.0 };
    Some((cost, hr, b, g))
}

/// The worst and best populated bins of a 4-bin condition family (e.g. `veh`).
fn extremes(d: &Data, family: &str) -> Option<(String, String)> {
    let present: Vec<String> = (0..4).map(|i| format!("{family}{i}")).filter(|k| d.get(k).frames >= MIN_FRAMES).collect();
    if present.len() < 2 {
        return None;
    }
    Some((present[present.len() - 1].clone(), present[0].clone()))
}

fn family_label(key: &str) -> Tx {
    let (fam, n) = key.split_at(3);
    let i: usize = n.parse().unwrap_or(0);
    let (label, range) = match fam {
        "veh" => ("advice.label_vehicles", format!("{}-{}", i * 100, i * 100 + 99).replace("300-399", "300+")),
        "ped" => ("advice.label_peds", format!("{}-{}", i * 50, i * 50 + 49).replace("150-199", "150+")),
        "obj" => ("advice.label_objects", format!("{}K-{}K", i * 2, i * 2 + 2).replace("6K-8K", "6K+")),
        _ => return lit(key.to_string()),
    };
    tx(label, &[("range", &lit(range))])
}

/// Everything the data says, best first. `target` is the target FPS, `auto` whether auto-tune is
/// on, `tier` the tier in use.
pub fn analyze(d: &Data, target: f32, auto: bool, tier: usize) -> Vec<Insight> {
    let mut out: Vec<Insight> = Vec::new();
    let mut add = |score: f32, title: String, action: Tx| out.push(Insight { score, title, action: action.loc, action_en: action.en });

    let minutes = d.play_ms as f32 / 60_000.0;
    if d.all.frames < 5 * MIN_FRAMES {
        add(
            0.5,
            format!("COLLECTING DATA {:.0} MIN", minutes),
            tx("advice.collecting", &[]),
        );
    }

    // --- tiers: what each step buys ------------------------------------------------------
    let have = |i: usize| d.tiers[i].acc.frames >= MIN_FRAMES;
    let mut best_meeting: Option<usize> = None;
    let mut best_fps = (0usize, 0.0f32);
    for i in 0..TIERS.len() {
        if !have(i) {
            continue;
        }
        let t = &d.tiers[i];
        let (avg, low) = (t.acc.fps(), t.low_fps(0.01));
        if avg > best_fps.1 {
            best_fps = (i, avg);
        }
        if best_meeting.is_none() && avg >= target * 0.97 && low >= target * 0.65 {
            best_meeting = Some(i);
        }
    }
    let any_tier = (0..TIERS.len()).any(have);
    match best_meeting {
        Some(i) => add(
            3.0 + if i != tier { 1.0 } else { 0.0 },
            format!("BEST LOOK AT {:.0} FPS: {}", target, TIERS[i].name),
            tx(
                "advice.best_look",
                &[
                    ("tier", &lit(TIERS[i].name.to_string())),
                    ("avg", &f1(d.tiers[i].acc.fps())),
                    ("low", &f1(d.tiers[i].low_fps(0.01))),
                    ("next_step", &tx(if auto { "advice.best_look_auto" } else { "advice.best_look_manual" }, &[])),
                ],
            ),
        ),
        None if any_tier => {
            let reach = round5(best_fps.1 * 0.95).max(20.0);
            add(
                6.0,
                format!("TARGET {:.0} OUT OF REACH", target),
                tx(
                    "advice.out_of_reach",
                    &[("best", &f1(best_fps.1)), ("tier", &lit(TIERS[best_fps.0].name.to_string())), ("reach", &lit(format!("{reach:.0}")))],
                ),
            );
        }
        None => {}
    }
    for i in 1..TIERS.len() {
        if !(have(i - 1) && have(i)) {
            continue;
        }
        let (a, b) = (&d.tiers[i - 1], &d.tiers[i]);
        let gain = b.acc.fps() / a.acc.fps().max(0.01) - 1.0;
        let low_gain = b.low_fps(0.01) / a.low_fps(0.01).max(0.01) - 1.0;
        if gain < 0.03 && low_gain < 0.05 {
            add(
                2.5,
                format!("{} ADDS NOTHING OVER {}", TIERS[i].name, TIERS[i - 1].name),
                tx(
                    "advice.adds_nothing",
                    &[
                        ("avg", &lit(format!("{:+}", pct(gain)))),
                        ("low", &lit(format!("{:+}", pct(low_gain)))),
                        ("tier", &lit(TIERS[i - 1].name.to_string())),
                    ],
                ),
            );
        } else if gain >= 0.10 || low_gain >= 0.15 {
            add(
                1.5,
                format!("{} GIVES +{}% OVER {}", TIERS[i].name, pct(gain), TIERS[i - 1].name),
                tx("advice.gives", &[("low", &lit(format!("{:+}", pct(low_gain))))]),
            );
        }
    }
    if auto {
        let total: u64 = d.tiers.iter().map(|t| t.auto_ms).sum();
        if total > 5 * 60_000 {
            let (i, t) = d.tiers.iter().enumerate().max_by_key(|(_, t)| t.auto_ms).unwrap();
            let share = t.auto_ms as f32 / total as f32;
            if share > 0.5 && i == TIERS.len() - 1 {
                add(
                    4.5,
                    format!("AUTO SITS AT {} {}% OF TIME", TIERS[i].name, pct(share)),
                    tx("advice.auto_bottom", &[]),
                );
            } else if share > 0.5 {
                add(1.0, format!("AUTO SETTLES ON {} {}%", TIERS[i].name, pct(share)), tx("advice.auto_settles", &[]));
            }
        }
    }

    // --- world load -----------------------------------------------------------------------
    for (fam, what, fix) in [
        ("veh", "TRAFFIC", "advice.fix_traffic"),
        ("ped", "CROWDS", "advice.fix_crowds"),
        ("obj", "OBJECT LOAD", "advice.fix_objects"),
    ] {
        if let Some((hi, lo)) = extremes(d, fam) {
            if let Some((cost, hr, _, _)) = compare(d, &hi, &lo) {
                if cost > 0.10 || hr > 2.0 {
                    add(
                        2.0 + cost * 10.0 + (hr - 1.0).max(0.0) * 0.5,
                        format!("{what} COSTS {}% FPS", pct(cost.max(0.0))),
                        tx(
                            "advice.load_cost",
                            &[
                                ("busy", &family_label(&hi)),
                                ("quiet", &family_label(&lo)),
                                ("cost", &lit(format!("{}", pct(cost.max(0.0))))),
                                ("ratio", &f1(hr)),
                                ("fix", &tx(fix, &[])),
                            ],
                        ),
                    );
                }
            }
        }
    }

    // --- weather --------------------------------------------------------------------------
    for (k, what, fix) in [
        ("wx_rain", "RAIN", "advice.fix_rain"),
        ("wx_storm", "STORMS", "advice.fix_storms"),
        ("wx_fog", "FOG", "advice.fix_fog"),
        ("wx_cloud", "CLOUDS", "advice.fix_clouds"),
    ] {
        if let Some((cost, hr, _, _)) = compare(d, k, "wx_clear") {
            if cost > 0.06 || hr > 2.0 {
                add(1.5 + cost * 10.0, format!("{what} COSTS {}% FPS", pct(cost.max(0.0))), tx("advice.weather_cost", &[("ratio", &f1(hr)), ("fix", &tx(fix, &[]))]));
            }
        }
    }

    // --- movement, camera, streaming ------------------------------------------------------
    if let Some((cost, hr, b, _)) = compare(d, "mv_fast", "mv_foot").or_else(|| compare(d, "mv_fast", "mv_still")) {
        if hr > 1.8 || cost > 0.12 {
            add(
                3.0 + (hr - 1.0).max(0.0) * 0.5,
                format!("FAST DRIVING HITCHES {:.1}X", hr),
                tx("advice.fast_driving", &[("rate", &f1(b.hitches_per_min())), ("cost", &lit(format!("{}", pct(cost.max(0.0)))))]),
            );
        }
    }
    if let Some((cost, hr, _, _)) = compare(d, "cam_turn", "cam_calm") {
        if hr > 1.8 || cost > 0.10 {
            add(
                2.5,
                format!("FAST CAMERA TURNS HITCH {:.1}X", hr),
                tx("advice.camera", &[("cost", &lit(format!("{}", pct(cost.max(0.0)))))]),
            );
        }
    }
    if let Some((cost, _, _, _)) = compare(d, "night", "day") {
        if cost > 0.10 {
            add(1.2, format!("NIGHT COSTS {}% FPS", pct(cost)), tx("advice.night", &[]));
        }
    }
    if let Some((cost, _, _, _)) = compare(d, "inside", "outside") {
        if cost > 0.10 {
            add(1.0, format!("INTERIORS COST {}% FPS", pct(cost)), tx("advice.interiors", &[]));
        }
    }
    if let Some((_, hr, _, _)) = compare(d, "damp_on", "damp_off") {
        if hr < 0.8 {
            add(1.0, format!("DAMPER CUTS HITCHES {}%", pct(1.0 - hr)), tx("advice.damper", &[]));
        }
    }

    // --- pacing and hitches ---------------------------------------------------------------
    if d.all.frames >= 3 * MIN_FRAMES {
        let avg = d.all.avg_ms();
        let j = d.all.jitter();
        if avg > 0.0 && j / avg > 0.35 {
            add(
                4.0,
                String::from("FRAME PACING UNEVEN"),
                tx(
                    "advice.pacing",
                    &[("swing", &f1(j)), ("avg", &f1(avg)), ("cap", &lit(format!("{:.0}", round5(d.tiers[tier].low_fps(0.01).max(20.0)))))],
                ),
            );
        }
        let hpm = d.all.hitches_per_min();
        if hpm > 4.0 {
            add(
                3.5,
                format!("{:.0} HITCHES PER MINUTE", hpm),
                tx("advice.hitches", &[]),
            );
        }
    }

    // --- hotspots -------------------------------------------------------------------------
    let global = d.all.hitch_rate().max(0.1);
    let mut spots: Vec<(&(i32, i32), &Acc)> =
        d.cells.iter().filter(|(_, a)| a.frames >= 300 && a.hitches >= 5 && a.hitch_rate() >= global * 3.0).collect();
    spots.sort_by(|a, b| b.1.hitches.cmp(&a.1.hitches));
    for ((cx, cy), a) in spots.into_iter().take(3) {
        let (x, y) = ((*cx as f32 + 0.5) * CELL_M, (*cy as f32 + 0.5) * CELL_M);
        add(
            2.0,
            format!("HOTSPOT {:.0},{:.0}: {} HITCHES", x, y, a.hitches),
            tx("advice.hotspot", &[("ratio", &f1(a.hitch_rate() / global)), ("fps", &f1(a.fps()))]),
        );
    }

    // --- benchmarks -----------------------------------------------------------------------
    if let (Some(last), true) = (d.benches.last(), d.benches.len() >= 2) {
        if let Some(prev) = d.benches.iter().rev().skip(1).find(|b| b.tier != last.tier) {
            add(
                1.3,
                format!("BENCH {} VS {}: {:+}%", TIERS[last.tier].name, TIERS[prev.tier].name, pct(last.avg / prev.avg.max(0.01) - 1.0)),
                tx(
                    "advice.bench",
                    &[("avg", &f1(last.avg)), ("prev_avg", &f1(prev.avg)), ("low", &f1(last.low1)), ("prev_low", &f1(prev.low1))],
                ),
            );
        }
    }

    // --- the mod itself -------------------------------------------------------------------
    if d.cost_ticks > 100 {
        let us = d.cost_us as f32 / d.cost_ticks as f32;
        if us > 300.0 {
            add(
                2.0,
                format!("MOD COSTS {:.2} MS PER TICK", us / 1000.0),
                tx("advice.mod_cost", &[]),
            );
        }
    }

    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// A plain-text report: per-tier table, conditions, hotspots, then the advice.
pub fn report(d: &Data, target: f32, auto: bool, tier: usize) -> String {
    let mut s = String::from("VIper FPS Framework - insights\n==============================\n\n");
    s += &format!(
        "Sessions {}  play {:.0} min  frames sampled {}  avg {:.1} fps  hitches {:.1}/min  jitter {:.2} ms\n\n",
        d.sessions, d.play_ms as f32 / 60_000.0, d.all.frames, d.all.fps(), d.all.hitches_per_min(), d.all.jitter()
    );
    s += "Tier      frames    avg fps  1% low  0.1% low  hitch/min  time(min)  auto(min)\n";
    for (i, t) in d.tiers.iter().enumerate() {
        s += &format!(
            "{:<8} {:>8} {:>9.1} {:>7.1} {:>9.1} {:>10.2} {:>10.1} {:>10.1}\n",
            TIERS[i].name, t.acc.frames, t.acc.fps(), t.low_fps(0.01), t.low_fps(0.001), t.acc.hitches_per_min(),
            t.dwell_ms as f32 / 60_000.0, t.auto_ms as f32 / 60_000.0
        );
    }
    s += "\nCondition   frames    avg fps  hitch/1000  jitter\n";
    for (k, a) in &d.ctx {
        s += &format!("{:<10} {:>8} {:>9.1} {:>11.2} {:>7.2}\n", k, a.frames, a.fps(), a.hitch_rate(), a.jitter());
    }
    let mut cells: Vec<(&(i32, i32), &Acc)> = d.cells.iter().filter(|(_, a)| a.hitches > 0).collect();
    cells.sort_by(|a, b| b.1.hitches.cmp(&a.1.hitches));
    s += "\nWorst map cells (200 m; centre x,y)\n";
    for ((cx, cy), a) in cells.into_iter().take(10) {
        s += &format!(
            "  {:>7.0},{:<7.0} hitches {:>4}  fps {:>5.1}  frames {}\n",
            (*cx as f32 + 0.5) * CELL_M, (*cy as f32 + 0.5) * CELL_M, a.hitches, a.fps(), a.frames
        );
    }
    s += "\nAdvice (most useful first)\n";
    for (n, i) in analyze(d, target, auto, tier).iter().enumerate() {
        s += &format!("{:>2}. {}\n    {}\n", n + 1, i.title, i.action_en);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(veh: usize, fast: bool) -> Context {
        Context { vehicles: veh, peds: 40, objects: 1000, in_vehicle: fast, speed: if fast { 40.0 } else { 0.0 }, valid: true, ..Default::default() }
    }

    #[test]
    fn bins_cover_the_range() {
        assert_eq!(bin_of(0.2), 0);
        assert_eq!(bin_of(16.7), 16);
        assert_eq!(bin_of(52.0), 50);
        assert_eq!(bin_of(99.9), 59);
        assert_eq!(bin_of(100.0), 60);
        assert_eq!(bin_of(499.0), 75);
        assert_eq!(bin_of(900.0), 76);
        for b in 0..BINS {
            assert_eq!(bin_of(bin_mid(b)), b, "bin {b}");
        }
    }

    #[test]
    fn low_from_histogram() {
        let mut t = TierData::default();
        for _ in 0..990 {
            t.bins[bin_of(10.0)] += 1;
        }
        for _ in 0..10 {
            t.bins[bin_of(52.0)] += 1;
        }
        let low = t.low_fps(0.01);
        assert!((low - 1000.0 / 52.5).abs() < 0.5, "{low}");
    }

    #[test]
    fn cells_floor_negative() {
        assert_eq!(cell_of(-2667.0, -6144.6), (-14, -31));
        assert_eq!(cell_of(10.0, 199.0), (0, 0));
        assert_eq!(cell_of(-0.5, 0.0), (-1, 0));
    }

    #[test]
    fn round_trip() {
        let mut d = Data::default();
        d.sessions = 3;
        for i in 0..2000 {
            d.record(16.0 + (i % 7) as f32, i % 100 == 0, 2, &ctx(250, i % 2 == 0));
        }
        d.dwell(2, 60_000, true);
        d.add_bench(Bench { tier: 2, avg: 58.0, low1: 40.0, low01: 30.0 });
        d.cost_ticks = 10;
        d.cost_us = 500;
        let e = Data::from_text(&d.to_text());
        assert_eq!(e.sessions, 3);
        assert_eq!(e.tiers[2].acc.frames, 2000);
        assert_eq!(e.tiers[2].bins, d.tiers[2].bins);
        assert_eq!(e.ctx.len(), d.ctx.len());
        assert_eq!(e.cells.len(), d.cells.len());
        assert_eq!(e.benches, d.benches);
        assert_eq!(e.all.frames, 2000);
        assert!((e.tiers[2].acc.fps() - d.tiers[2].acc.fps()).abs() < 0.01);
    }

    #[test]
    fn finds_traffic_and_streaming_costs() {
        let mut d = Data::default();
        // Light traffic on foot: 60 fps, rare hitches.
        for i in 0..3000 {
            d.record(16.7, i % 500 == 0, 0, &ctx(50, false));
        }
        // Heavy traffic driving fast: 40 fps, many hitches.
        for i in 0..3000 {
            let ms = if i % 40 == 0 { 70.0 } else { 25.0 };
            d.record(ms, ms > 50.0, 0, &ctx(350, true));
        }
        d.play_ms = 10 * 60_000;
        let ins = analyze(&d, 60.0, false, 0);
        let titles: Vec<&str> = ins.iter().map(|i| i.title.as_str()).collect();
        assert!(titles.iter().any(|t| t.starts_with("TRAFFIC COSTS")), "{titles:?}");
        assert!(titles.iter().any(|t| t.starts_with("FAST DRIVING HITCHES")), "{titles:?}");
        assert!(titles.iter().any(|t| t.starts_with("TARGET 60 OUT OF REACH")), "{titles:?}");
        // Sorted best first.
        assert!(ins.windows(2).all(|w| w[0].score >= w[1].score));
        let r = report(&d, 60.0, false, 0);
        assert!(r.contains("Advice"));
    }

    #[test]
    fn useless_tier_step_is_flagged() {
        let mut d = Data::default();
        for _ in 0..2000 {
            d.record(20.2, false, 1, &Context::default());
            d.record(20.1, false, 2, &Context::default());
        }
        let ins = analyze(&d, 60.0, false, 2);
        assert!(ins.iter().any(|i| i.title == "MEDIUM ADDS NOTHING OVER HIGH"), "{ins:?}");
    }

    #[test]
    fn insight_titles_use_the_overlay_font() {
        let mut d = Data::default();
        for i in 0..4000 {
            d.record(if i % 9 == 0 { 80.0 } else { 18.0 }, i % 9 == 0, 3, &ctx(i % 400, i % 3 == 0));
        }
        d.play_ms = 20 * 60_000;
        for ins in analyze(&d, 60.0, true, 3) {
            for c in ins.title.chars() {
                assert!(c == ' ' || crate::font::glyph(c).is_some(), "{c:?} in {}", ins.title);
            }
        }
    }
}
