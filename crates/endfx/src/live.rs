//! B104g: the sim's live layers, handed to the scene in one place.
//!
//! The wallpaper pushes these every animation tick ([`crate`]'s `animate`), and
//! a bench that measures the wallpaper has to push exactly the same ones — in
//! B104e/f the dusk bench fed the scene only walkers, cars, parked cars and
//! movers, so its night came out at half a millisecond while the owner's desktop
//! spent eleven. Every layer that was missing is wired here once, and both the
//! wallpaper and the spike call it: a bench cannot drift from the thing it is
//! measuring.
//!
//! Cost discipline (D71): these are dirty-rectangle producers. Nothing here is
//! throttled, cut or thinned; each layer damages the boxes it actually changed.

use render::scene::Scene;

/// What one [`Layers::civic`] comparison found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Civic {
    /// Nothing changed: the frame's own comparison was the whole cost.
    Idle,
    /// The civic look was re-handed and its plumes stepped.
    Drawn,
    /// A lot became vacant, burnt or dark: the city's sprites must be attached again.
    RebuildCity,
}

/// The stateful half of the live wiring: the civic tracker, and the last window
/// plan handed over (so the plan is only rebuilt when the hour or the town moves).
#[derive(Default)]
pub struct Layers {
    civic: crate::civic::Tracker,
    win_hour: f64,
    win_people: usize,
    win_first: bool,
    /// B170: wall-clock minutes the windows have seen (the hour, unwrapped over
    /// midnight) and the weather's clock on it.
    win_min: f64,
    win_air: sim::winopen::AirClock,
}

impl Layers {
    pub fn new() -> Self {
        Self { win_first: true, ..Self::default() }
    }

    /// B49/B49b: the delivery drones, the technology crews and the rotors.
    /// Called every animation tick, before the composite.
    pub fn movers(&mut self, scene: &mut Scene, sim: &sim::Sim) {
        scene.set_drones(crate::kinds::drone_positions(sim));
        scene.set_tech_crews(sim.tech().crews());
        scene.turbine_tick();
        // B243: a themed world's movers (sails, night glows, flyers).
        scene.theme_tick();
    }

    /// B39/B48a: the settlers' party, the trees coming down, the camp and the
    /// felled logs. They interpolate off the smooth clock, so this is only
    /// wanted while the party is out (the caller's gate, as in the wallpaper).
    pub fn settlers(&mut self, scene: &mut Scene, sim: &sim::Sim) {
        let t = sim.smooth_time();
        scene.set_settlers(sim.settlers_at(t));
        scene.set_falling(sim.falling_at(t));
        scene.set_camp(
            sim.camp()
                .map(|c| (sim.founding.0, sim.founding.1, c.tents, c.fire_ok.then_some(c.fire))),
        );
        scene.set_logs(sim.log_piles().iter().map(|p| (p.x, p.y, p.kind)).collect());
    }

    /// B72 (D78): which of every building's windows are lit at `hour`. The plan
    /// is rebuilt when the hour has moved a minute or the town's people changed,
    /// and the scene repaints only the panes that actually switch.
    /// Returns true when a plan was handed over.
    pub fn windows(&mut self, scene: &mut Scene, sim: &sim::Sim, hour: f64) -> bool {
        let people = sim.people.list.len();
        if !self.win_first
            && (hour - self.win_hour).abs() < 1.0 / 60.0
            && people == self.win_people
        {
            return false;
        }
        if !(0.0..24.0).contains(&hour) {
            return false;
        }
        // B170: minutes pass as the hour does (a jump backwards is a new day).
        let first = self.win_first;
        let dh = if first { 0.0 } else { (hour - self.win_hour).rem_euclid(24.0) };
        self.win_min += dh.min(12.0) * 60.0;
        self.win_first = false;
        self.win_hour = hour;
        self.win_people = people;
        scene.set_window_plan(&crate::kinds::window_plan(sim, hour as f32));
        scene.set_window_company(&crate::kinds::window_company(sim, hour as f32));
        let air = crate::kinds::air_of(&scene.weather());
        let ages = self.win_air.update(self.win_min, &air);
        scene.set_window_open(&crate::kinds::window_open_plan(sim, hour as f32, &air, ages));
        true
    }

    /// B52: the civic layer. A fresh look is due every ten sim minutes or when
    /// the civic epoch moves; in between the plumes and the smoke are stepped.
    pub fn civic(&mut self, scene: &mut Scene, sim: &sim::Sim, clock: f32) -> Civic {
        scene.set_civic_clock(clock);
        if !crate::civic::due(sim, &self.civic) {
            scene.civic_tick();
            return Civic::Idle;
        }
        let objs = crate::kinds::objects(sim);
        if crate::civic::sync(scene, sim, &objs, &mut self.civic) {
            Civic::RebuildCity
        } else {
            Civic::Drawn
        }
    }
}

/// B62: what the calendar and the sky have scheduled, as the renderer's own
/// `Events` (the crowd, the band and the performers all hang off it). `day` is
/// the local civil day, `hour` the local hour.
pub fn events(seed: u64, day: i64, hour: f32) -> world::spectacle::Active {
    world::spectacle::active(seed, day, hour)
}

/// B212: the same, on the user's country's calendar (`world::customs`).
pub fn events_in(
    seed: u64,
    day: i64,
    hour: f32,
    place: &world::spectacle::Place,
    sunset: Option<f32>,
) -> world::spectacle::Active {
    world::spectacle::active_in(seed, day, hour, place, sunset)
}

/// The renderer's events from the schedule's.
pub fn render_events(a: world::spectacle::Active) -> render::spectacle::Events {
    render::spectacle::Events {
        festival: a.festival,
        parade: a.parade,
        fireworks: a.fireworks,
        night_market: a.night_market,
        show_secs: a.fireworks_secs,
        show_rate: a.fireworks_rate,
        christmas_market: a.christmas_market,
        halloween: a.halloween,
        halloween_scale: a.halloween_scale,
        marathon: a.marathon,
        countdown: a.countdown,
        private: a.private,
    }
}
