//! B128: the "City Statistics" view (D118 §7, T21) — the whole city's books
//! on one page of the settings window. The wallpaper still shows nothing
//! extra (D118: the wallpaper stays clean); the reader comes here.
//!
//! The page renders a [`sim::city_stats::CityStats`] snapshot and nothing
//! else, so what a person is shown is exactly the sim's own figures: the
//! parity test in `crates/sim/src/city_stats_tests.rs` reads every field
//! against the live sim, and the tests here cover what this side adds — the
//! D117 ×100 people rule, the money formatting, and the sparkline maths.
//!
//! The data is the city's last save: the wallpaper rewrites it atomically
//! every five minutes while it runs, so the page is at most one save behind
//! the city it describes.

use std::path::PathBuf;

use eframe::egui;
use sim::city_stats::{CityStats, DaySample};

// ---------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------

/// What a frame of the stats view is working with (B128): loading on a
/// background thread (a big save regenerates its terrain, which takes a
/// moment), the loaded page, or why it could not.
enum LoadState {
    Idle,
    Busy,
    Ready(Box<CityStats>),
    Failed(String),
}

/// The "City Statistics" view (B128). Data is loaded on a thread and comes
/// back on `rx`, so the window never blocks; the snapshot is rebuilt from the
/// save whenever the wallpaper has re-written it (every five minutes) or the
/// reader asks.
pub struct StatsUi {
    /// The save to read (a rig's `--save` or the wallpaper's own).
    save_path: PathBuf,
    state: LoadState,
    rx: Option<std::sync::mpsc::Receiver<Result<CityStats, String>>>,
    at: Option<std::time::Instant>,
}

impl StatsUi {
    pub fn new(save: Option<PathBuf>) -> Self {
        StatsUi {
            save_path: save.unwrap_or_else(present::default_save_path),
            state: LoadState::Idle,
            rx: None,
            at: None,
        }
    }

    /// Kick off a load on a thread. Safe to call while one is running: the
    /// newest result wins (the older receiver is dropped).
    pub fn start_load(&mut self) {
        let path = self.save_path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        self.at = Some(std::time::Instant::now());
        std::thread::spawn(move || {
            let r = (|| {
                if !path.is_file() {
                    return Err(format!("no city at {} yet: the wallpaper builds one once it runs", path.display()));
                }
                let s = sim::Sim::load(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let st = s.stats_snapshot();
                Ok(st)
            })();
            let _ = tx.send(r);
        });
        self.state = LoadState::Busy;
    }

    /// Is a load running on the background thread.
    pub fn is_busy(&self) -> bool {
        matches!(self.state, LoadState::Busy)
    }

    /// Is a page on hand (so the tab switch does not reload needlessly).
    pub fn is_loaded(&self) -> bool {
        matches!(self.state, LoadState::Ready(_))
    }

    /// Poll the load thread; the caller repaints, so the window never blocks.
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(Ok(st)) => {
                self.state = LoadState::Ready(Box::new(st));
                self.rx = None;
            }
            Ok(Err(e)) => {
                self.state = LoadState::Failed(e);
                self.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(_) => {
                self.state = LoadState::Idle;
                self.rx = None;
            }
        }
    }

    /// The whole stats view (B128): the frame around the page, and the page.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        // The wallpaper rewrites the save every five minutes; follow it
        // quietly, so the page is the city now, not the city at open time.
        let stale = self.at.is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(295));
        if stale && !matches!(self.state, LoadState::Busy) {
            self.start_load();
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::same(20)))
            .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut reload = false;
                match &self.state {
                    LoadState::Idle | LoadState::Busy => {
                        ui.add_space(ui.available_height() * 0.35);
                        ui.vertical_centered(|ui| {
                            ui.strong("Reading the city…");
                            ui.label(egui::RichText::new(format!("from {}", self.save_path.display())).weak().small());
                        });
                    }
                    LoadState::Failed(e) => {
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(format!("There is no city to show. {e}")));
                        ui.label(egui::RichText::new(
                            "The statistics are the ones the running city keeps: start the wallpaper, \
                             then come back here.",
                        ));
                        ui.add_space(8.0);
                        if ui.button("Try again").clicked() {
                            reload = true;
                        }
                    }
                    LoadState::Ready(st) => {
                        let st = &**st;
                        if ui.button("Refresh now").clicked() {
                            reload = true;
                        }
                        page(ui, st);
                    }
                }
                if reload {
                    self.start_load();
                }
            });
        });
    }
}
/// D117/D118: the stats page shows people ×100 (`sim::display_population`)
/// and money ×100 as well — a city of 40,000 readers keeps a treasury a real
/// city of 40,000 would recognise. One constant, so every figure on the page
/// shares the scale.
pub const MONEY_PER_CREDIT: u64 = sim::PEOPLE_PER_RESIDENT as u64;

/// A people count as the page shows it: "78,400".
pub fn people_str(n: u64) -> String {
    sim::format_people(n)
}

/// A sim-credit sum as the page shows it: "$7,800" (×100, D117 scale).
pub fn money_str(credits: i64) -> String {
    // Money rides the same scale as the people: D118 §7.
    format!("${}", sim::format_people((credits.max(0) as u64) * MONEY_PER_CREDIT))
}

/// A signed sim-credit sum: "+$1,200" / "-$340".
pub fn money_signed(credits: i64) -> String {
    if credits >= 0 {
        format!("+{}", money_str(credits))
    } else {
        format!("-{}", money_str(-credits))
    }
}

/// A share of people as the page shows it: "73.7 %".
pub fn pct_str(part: u32, whole: u32) -> String {
    if whole == 0 {
        return "—".to_string();
    }
    let p = 100.0 * part as f32 / whole as f32;
    format!("{p:.1} %")
}

/// A count as the page shows it: "4" — incidents and vehicles are not
/// scaled (D117 scales people, D118 §0.4 keeps incidents 1:1).
pub fn count_str(n: u32) -> String {
    n.to_string()
}

/// A rate as the page shows it: "0.4 %".
pub fn rate_str(v: f32) -> String {
    format!("{:.1} %", v * 100.0)
}

/// A price index as the page shows it (1.00 = the founding's level).
pub fn index_str(v: f32) -> String {
    format!("{:.2}", v)
}

/// A sim mood (-1..1) as the page shows it: "+0.42".
pub fn mood_str(m: f32) -> String {
    if m >= 0.0 {
        format!("+{m:.2}")
    } else {
        format!("{m:.2}")
    }
}

/// One sparkline sample ready to draw: the y values normalised to 0..1 across
/// the series' own range (empty series → none).
pub fn sparkline_values(vals: &[f64]) -> Option<Vec<f64>> {
    let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if vals.len() < 2 || !min.is_finite() || max - min <= 0.0 {
        return None;
    }
    Some(vals.iter().map(|v| (v - min) / (max - min)).collect())
}

/// The x100-safe population line for the header: "470,000 people · city".
pub fn population_line(st: &CityStats) -> String {
    format!(
        "{} people · {}",
        people_str(sim::display_population(st.population)),
        st.era_name
    )
}

/// The age-split line: "children 900 · working adults 4,700 · retired 900".
pub fn age_line(st: &CityStats) -> String {
    format!(
        "children {} · working adults {} · retired {}",
        people_str(sim::display_population(st.children)),
        people_str(sim::display_population(st.adults)),
        people_str(sim::display_population(st.elders)),
    )
}

/// The employment line: "5,100 of 5,700 working adults have a job (89.5 %)".
pub fn employment_line(st: &CityStats) -> String {
    format!(
        "{} of {} working adults have a job ({})",
        people_str(sim::display_population(st.employed)),
        people_str(sim::display_population(st.adults)),
        pct_str(st.employed, st.adults),
    )
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/// The job a trade reads as, for the employers table (the sim's own words).
fn employer_trade(k: sim::people::JobKind) -> &'static str {
    sim::city_stats::job_label(k)
}

/// A section heading inside the page.
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(title).strong());
    ui.separator();
}

/// One label / value row of the ledger, the value right-aligned. A plain
/// horizontal line: bare `with_layout` would take the rest of the page's
/// height for itself.
fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).weak());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Clear the scroll bar's lane, which overlays the right margin.
            ui.add_space(10.0);
            ui.monospace(value);
        });
    });
}

/// The whole page (B128): header, demography, treasury, services, transit and
/// the 30-day trends, in the sim's own numbers.
fn page(ui: &mut egui::Ui, st: &CityStats) {
    // ---- the header ------------------------------------------------------
    ui.horizontal(|ui| {
        ui.heading(&st.city_name);
        ui.label(egui::RichText::new(format!("· day {} · {}", st.day, st.era_name)).weak());
    });
    ui.label(
        egui::RichText::new(format!("the books of day {}, read from the city's own save", st.books_day))
            .weak()
            .small(),
    );

    // ---- demography ------------------------------------------------------
    section(ui, "Population and jobs");
    ui.label(egui::RichText::new(population_line(st)).size(19.0));
    ui.label(egui::RichText::new(format!(
        "{} residents of {} households",
        people_str(sim::display_population(st.residents)),
        people_str(sim::display_population(st.households.max(0) as u32)),
    )).weak());
    // The age split as a proportion bar; the legend under it with the plain
    // numbers, so the shape reads before the figures do.
    age_bar(ui, st);
    ui.horizontal(|ui| {
        ui.monospace(egui::RichText::new("■").color(egui::Color32::from_rgb(126, 172, 214)).small());
        ui.label(egui::RichText::new("children").weak().small());
        ui.monospace(egui::RichText::new("■").color(egui::Color32::from_rgb(222, 168, 84)).small());
        ui.label(egui::RichText::new("working adults").weak().small());
        ui.monospace(egui::RichText::new("■").color(egui::Color32::from_rgb(146, 155, 168)).small());
        ui.label(egui::RichText::new("retired").weak().small());
        ui.label(egui::RichText::new(age_line(st)).small().weak());
    });
    ui.add_space(2.0);
    ui.label(employment_line(st));
    row(ui, "of those wanting work have none", &rate_str(st.unemployment));
    row(ui, "job seats the city holds open", &people_str(sim::display_population(st.job_free)));
    ui.add_space(4.0);
    ui.label(egui::RichText::new("The largest employers").weak());
    employers_table(ui, st);
    ui.add_space(4.0);
    row(ui, "median income, a day, each", &money_str(st.median_income as i64));
    row(ui, "median household rent, a day", &money_str(st.median_rent as i64));

    // ---- the treasury ----------------------------------------------------
    section(ui, "Municipal treasury");
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Economic climate:").weak());
        ui.strong(st.mood_word);
        mood_bar(ui, st.mood);
        ui.label(egui::RichText::new(mood_str(st.mood)).weak());
    });
    ui.add_space(4.0);
    ui.label(egui::RichText::new(money_str(st.treasury)).size(19.0));
    row(ui, "the treasury; may fall to", &money_signed(st.floor));
    if st.defer > 0 {
        ui.label(
            egui::RichText::new(if st.defer >= 2 {
                "in deficit: new services wait, and fleet growth is thinned"
            } else {
                "in deficit: new services and road works wait"
            })
            .color(egui::Color32::from_rgb(230, 180, 90)),
        );
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new(format!("A day's revenues — {}", money_str(st.revenue))).weak());
    ledger(ui, 4, &[
        ("household income tax", money_str(st.income_tax)),
        ("sales tax", money_str(st.sales_tax)),
        ("property tax", money_str(st.property_tax)),
        ("transit fares", money_str(st.fares)),
    ]);
    if st.bailout_today > 0 {
        row(ui, "the emergency loan the books had to take", &money_str(st.bailout_today));
    }
    ui.add_space(2.0);
    ui.label(egui::RichText::new(format!("A day's spending — {}", money_str(st.expense))).weak());
    ledger(ui, 5, &[
        ("police", money_str(st.expense_lines[0])),
        ("fire", money_str(st.expense_lines[1])),
        ("medical", money_str(st.expense_lines[2])),
        ("transit operations", money_str(st.expense_lines[3])),
        ("schools", money_str(st.expense_lines[4])),
        ("parks", money_str(st.expense_lines[5])),
        ("roads", money_str(st.expense_lines[6])),
        ("other", money_str(st.expense_lines[7])),
    ]);
    if st.expense > st.revenue {
        row(ui, "a day in the red", &money_signed(st.expense - st.revenue));
    } else {
        row(ui, "a day in the black", &money_signed(st.revenue - st.expense));
    }
    ui.add_space(4.0);
    row(ui, "wages the town paid, a day", &money_str(st.wages_paid));
    row(ui, "shop takings, a day", &money_str(st.shop_revenue));
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Price indices (1.00 is the founding's level)").weak());
    ui.monospace(format!(
        "rent {:>5}   wages {:>5}   goods {:>5}   fares {:>5}",
        index_str(st.prices.rent),
        index_str(st.prices.wage),
        index_str(st.prices.goods),
        index_str(st.prices.fare),
    ));

    // ---- emergency services and public works -----------------------------
    section(ui, "Emergency services and public works");
    if st.fire_now {
        ui.label(
            egui::RichText::new("a fire is burning now — the crews are on the scene")
                .color(egui::Color32::from_rgb(230, 120, 100)),
        );
    }
    ledger(ui, 6, &[
        ("fires reported since the founding", count_str(st.fires_total)),
        ("minutes from alarm to the first engine out", format!("{} min", st.fire_dispatch_minutes)),
        ("hours from alarm to the fire held", format!("{} h", st.fire_containment_hours)),
        ("crash scenes the police attended", count_str(st.crashes_total)),
        ("crash scenes today", count_str(st.crashes_today)),
        ("blackouts the grid has had", count_str(st.blackouts_total)),
    ]);
    if st.blackout_now {
        ui.label(
            egui::RichText::new("a district is dark right now — repair crews are out")
                .color(egui::Color32::from_rgb(230, 180, 90)),
        );
    }

    // ---- transit ---------------------------------------------------------
    section(ui, "Transit");
    ledger(ui, 7, &[
        ("train boardings since the founding", people_str(sim::display_population(st.boardings_total))),
        ("boardings today", people_str(sim::display_population(st.boardings_today))),
        ("of those in the rush hours", people_str(sim::display_population(st.boardings_rush))),
        ("visitors the trains brought", people_str(sim::display_population(st.visitors_total))),
    ]);
    ui.add_space(2.0);
    let mut services = Vec::new();
    if st.bus_lines > 0 {
        services.push(format!("{} bus lines with {} stops", st.bus_lines, st.bus_stops));
    }
    if st.tram_stops > 0 {
        services.push(format!("{} tram stops", st.tram_stops));
    }
    if let Some(tier) = st.station_tier {
        services.push(format!("a {tier}"));
    }
    if st.subway_open {
        services.push(format!("the subway, {} stations", st.subway_stations));
    } else if st.subway_stage > 0 {
        services.push(format!("subway works, stage {} of 4", st.subway_stage));
    }
    if st.electrified {
        services.push("the main line runs electric".to_string());
    }
    if services.is_empty() {
        ui.label(egui::RichText::new("no services yet: the town's first bus line comes at the town era").weak());
    } else {
        ui.label(services.join(" · "));
    }

    // ---- history ----------------------------------------------------------
    section(ui, "The last 30 days");
    trends(ui, st);
    ui.add_space(4.0);
}

/// The age split bar (children / working adults / retired), drawn true to the
/// census; an empty roster draws a thin rule, nothing dramatic.
fn age_bar(ui: &mut egui::Ui, st: &CityStats) {
    let total = st.children + st.adults + st.elders;
    let (r, _resp) = ui.allocate_exact_size(egui::vec2(ui.available_width() - 14.0, 8.0), egui::Sense::hover());
    let painter = ui.painter_at(r);
    if total == 0 {
        painter.line_segment(
            [r.left_center(), r.right_center()],
            egui::Stroke::new(1.0_f32, ui.visuals().text_color().gamma_multiply(0.3)),
        );
        return;
    }
    let parts = [
        (st.children, egui::Color32::from_rgb(126, 172, 214)),
        (st.adults, egui::Color32::from_rgb(222, 168, 84)),
        (st.elders, egui::Color32::from_rgb(146, 155, 168)),
    ];
    let w = r.width() / total as f32;
    let mut x = r.left();
    for (n, c) in parts {
        let w2 = w * n as f32;
        if w2 >= 1.0 {
            painter.rect_filled(
                egui::Rect::from_min_max(egui::pos2(x, r.top()), egui::pos2(x + w2, r.bottom())),
                egui::CornerRadius::ZERO,
                c,
            );
        }
        x += w2;
    }
}

/// The mood gauge: a mark at the sim's mood over a centred -1..1 range, the
/// bar filled from the middle.
fn mood_bar(ui: &mut egui::Ui, mood: f32) {
    let (r, _resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width() * 0.22, 8.0), egui::Sense::hover());
    let painter = ui.painter_at(r);
    let mid = r.left() + r.width() / 2.0;
    painter.line_segment(
        [egui::pos2(mid, r.top() - 2.0), egui::pos2(mid, r.bottom() + 2.0)],
        egui::Stroke::new(1.0_f32, ui.visuals().text_color().gamma_multiply(0.5)),
    );
    let x = mid + (mood.clamp(-1.0, 1.0) * 0.5 * r.width());
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(mid.min(x), r.top()), egui::pos2(mid.max(x), r.bottom())),
        egui::CornerRadius::ZERO,
        egui::Color32::from_rgb(146, 200, 84),
    );
}

/// The employers table: name, trade, staff against seats, monospace so the
/// numbers line up.
fn employers_table(ui: &mut egui::Ui, st: &CityStats) {
    egui::Grid::new("b128_employers")
        .num_columns(3)
        .spacing([10.0, 3.0])
        .show(ui, |ui| {
            ui.monospace("employer");
            ui.monospace("trade");
            ui.monospace("staff");
            ui.end_row();
            for e in &st.employers {
                ui.label(&e.name);
                ui.label(egui::RichText::new(employer_trade(e.kind)).weak());
                ui.monospace(format!(
                    "{} / {} seats",
                    people_str(sim::display_population(e.staff)),
                    people_str(sim::display_population(e.capacity)),
                ));
                ui.end_row();
            }
        });
}

/// A right-aligned ledger (label left, value right), monospace. The caller
/// formats each cell: money is the money line, people ride the D117 scale,
/// counts stay counts (incidents are not scaled).
fn ledger(ui: &mut egui::Ui, salt: u8, lines: &[(&str, String)]) {
    egui::Grid::new(("b128_ledger", salt))
        .num_columns(2)
        .spacing([12.0, 2.0])
        .show(ui, |ui| {
            for (label, v) in lines {
                ui.label(egui::RichText::new(*label).weak());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0); // clear the scroll bar's lane
                    ui.monospace(v);
                });
                ui.end_row();
            }
        });
}

/// The 30-day sparklines: population, treasury, mood (B128). Minimal lines
/// with their endpoints named; fewer than two days of books shows why not.
fn trends(ui: &mut egui::Ui, st: &CityStats) {
    if st.history.len() < 2 {
        ui.label(
            egui::RichText::new(
                "the city has fewer than two days of books yet; the trends begin once the daily \
                 books have run a while",
            )
            .weak(),
        );
        return;
    }
    spark(ui, "population", &series_of(st, |d| d.population as f64), |v| {
        people_str(sim::display_population(v as u32))
    });
    spark(ui, "treasury", &series_of(st, |d| d.treasury as f64), |v| money_str(v as i64));
    spark(ui, "economic mood", &series_of(st, |d| d.mood as f64), |v| mood_str(v as f32));
    ui.label(
        egui::RichText::new(format!(
            "day {} — day {}",
            st.history.first().map_or(0, |h| h.day),
            st.history.last().map_or(0, |h| h.day)
        ))
        .weak(),
    );
}

fn series_of(st: &CityStats, f: impl Fn(&DaySample) -> f64) -> Vec<f64> {
    st.history.iter().map(f).collect()
}

/// One sparkline: the name and its start → end above a 40 px chart with a
/// quiet fill, so the shape reads and the numbers name the ends.
fn spark(ui: &mut egui::Ui, label: &str, vals: &[f64], fmt: impl Fn(f64) -> String) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).weak().small());
        if let (Some(a), Some(b)) = (vals.first(), vals.last()) {
            ui.monospace(
                egui::RichText::new(format!("{}  →  {}", fmt(*a), fmt(*b))).small(),
            );
        }
    });
    let (r, _resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width() - 14.0, 40.0), egui::Sense::hover());
    let painter = ui.painter_at(r);
    let Some(norm) = sparkline_values(vals) else {
        painter.line_segment(
            [r.left_center(), r.right_center()],
            egui::Stroke::new(1.0_f32, ui.visuals().text_color().gamma_multiply(0.25)),
        );
        return;
    };
    let n = norm.len();
    let pts: Vec<egui::Pos2> = (0..n)
        .map(|i| {
            egui::pos2(
                r.left() + r.width() * (i as f32 / (n - 1).max(1) as f32),
                r.top() + (r.height() * (1.0 - norm[i] as f32)),
            )
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(
        {
            let mut fill = pts.clone();
            fill.push(egui::pos2(r.right(), r.bottom()));
            fill.push(egui::pos2(r.left(), r.bottom()));
            fill
        },
        egui::Color32::from_rgba_unmultiplied(146, 200, 140, 36),
        egui::Stroke::NONE,
    ));
    painter.add(egui::Shape::line(pts, egui::Stroke::new(1.4_f32, egui::Color32::from_rgb(146, 200, 140))));
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use sim::city_stats::Employer;
    use sim::econ::Prices;

    fn page() -> CityStats {
        CityStats {
            day: 41,
            books_day: 40,
            city_name: "test".into(),
            era_name: "town",
            population: 4_700,
            residents: 4_500,
            children: 1_100,
            adults: 2_900,
            elders: 700,
            employed: 2_000,
            seeking: 2_250,
            unemployment: 0.111,
            job_capacity: 2_600,
            job_free: 300,
            employers: vec![
                Employer {
                    name: "Halden Freight".into(),
                    kind: sim::people::JobKind::Office,
                    staff: 640,
                    capacity: 660,
                },
                Employer {
                    name: "Quinn's bakery".into(),
                    kind: sim::people::JobKind::Shop,
                    staff: 12,
                    capacity: 12,
                },
            ],
            households: 1_900,
            median_income: 58.0,
            median_rent: 15.0,
            treasury: 21_500,
            floor: -4_000,
            defer: 0,
            income_tax: 1_200,
            sales_tax: 500,
            property_tax: 900,
            fares: 60,
            revenue: 2_660,
            expense: 2_100,
            expense_lines: [500, 300, 400, 250, 200, 150, 250, 50],
            bailout_today: 0,
            wages_paid: 9_600,
            shop_revenue: 4_200,
            prices: Prices { rent: 1.35, wage: 1.12, goods: 1.08, fare: 1.05 },
            mood: 0.42,
            mood_word: "boom times",
            fires_total: 7,
            fire_now: false,
            fire_dispatch_minutes: 10,
            fire_containment_hours: 3,
            blackouts_total: 3,
            blackout_now: false,
            crashes_total: 41,
            crashes_today: 2,
            boardings_total: 5_300,
            boardings_today: 210,
            boardings_rush: 2_800,
            visitors_total: 860,
            bus_lines: 2,
            bus_stops: 26,
            tram_stops: 6,
            subway_open: false,
            subway_stage: 0,
            subway_stations: 0,
            station_tier: Some("town station"),
            electrified: false,
            history: (0..30)
                .map(|i| DaySample {
                    day: 12 + i,
                    population: (4_000 + i * 24) as u32,
                    residents: (3_900 + i * 24) as u32,
                    treasury: 19_000 + i as i64 * 90,
                    mood: 0.1 + i as f32 * 0.01,
                })
                .collect(),
        }
    }

    /// D117: every people figure on the page is ×100, through the sim's own
    /// helper — the header, the age split and the employment line agree.
    #[test]
    fn the_people_figures_use_the_d117_scale() {
        let st = page();
        assert!(population_line(&st).starts_with("470,000 people"), "got {}", population_line(&st));
        assert!(age_line(&st).contains("children 110,000"), "got {}", age_line(&st));
        assert!(age_line(&st).contains("working adults 290,000"));
        assert!(age_line(&st).contains("retired 70,000"));
        assert!(&*format!("{} households", people_str(sim::display_population(1_900))) == "190,000 households");
        assert!(population_line(&st).ends_with("town"));
        assert!(employment_line(&st).contains("200,000 of 290,000"), "got {}", employment_line(&st));
        assert!(employment_line(&st).contains("69.0 %"));
    }

    /// Money reads on the D117 scale too, with the leading sign kept.
    #[test]
    fn money_reads_on_the_people_scale() {
        assert_eq!(money_str(21_500), "$2,150,000");
        assert_eq!(money_str(0), "$0");
        assert_eq!(money_signed(-340), "-$34,000");
        assert_eq!(money_signed(1_200), "+$120,000");
        assert_eq!(pct_str(889, 1000), "88.9 %");
        assert_eq!(pct_str(0, 0), "—");
        assert_eq!(rate_str(0.111), "11.1 %");
        assert_eq!(index_str(1.353), "1.35");
        assert_eq!(mood_str(-0.42), "-0.42");
    }

    /// The sparkline maths is a plain min-max normalisation of the series,
    /// and an empty or flat series draws nothing rather than nonsense.
    #[test]
    fn sparklines_normalise_the_series() {
        assert!(sparkline_values(&[]).is_none());
        assert!(sparkline_values(&[5.0]).is_none());
        assert!(sparkline_values(&[3.0, 3.0, 3.0]).is_none());
        let v = sparkline_values(&[1.0, 2.0, 3.0]).unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], 0.0);
        assert_eq!(v[2], 1.0);
        // A dip keeps its dip.
        let v = sparkline_values(&[4.0, 1.0, 4.0]).unwrap();
        assert_eq!(v[1], 0.0);
    }

    /// The chart series come off the history's own samples.
    #[test]
    fn the_chart_series_read_the_history() {
        let st = page();
        let pop: Vec<f64> = st.history.iter().map(|d| d.population as f64).collect();
        assert_eq!(pop.len(), 30);
        assert_eq!(pop[0], 4_000.0);
        let tres: Vec<f64> = st.history.iter().map(|d| d.treasury as f64).collect();
        assert_eq!(tres[1], 19_090.0);
        let mood: Vec<f64> = st.history.iter().map(|d| d.mood as f64).collect();
        assert!((mood[0] - 0.1).abs() < 1e-3);
    }
}
