# Changelog

All notable changes to Citylive 2. The release workflow publishes the section of the tagged version as the
GitHub release notes, so each release needs a `## [x.y.z] - date` heading here before it is tagged.

## [0.4.1] - 2026-11-29

- Fixes the Windows update from 0.2.0 leaving the old program in place: the installer now waits for the
  old program to close, moves it aside before writing, and fails (with an exit code and `install.log`)
  instead of finishing half done; the program retries a failed install once on the next start.
- Cleans up after that update: the old program left beside the new one (`citylive.exe.old`) is removed
  (retried for a few starts, since Windows keeps it locked for a moment), `install.log` collects every
  step of the run, and installers for this version or older are deleted from the update folder.
- The Windows installer now really finds and closes a running Citylive 2 before replacing it (it never could
  before, so installing over a running copy left the old one running).

## [0.4.0] - 2026-11-28

Citylive 2 gets its first major update: a richer, smoother picture, living streets and windows, a growing railway, working emergency responders, true seasons and weather, and a crisp new look. Your existing saved cities carry straight over with all their land, buildings and residents kept.

### Look and light

- Balanced colour and light: daylight, golden hour and night lighting were re-tuned to bring out authentic building materials without washing out colours or darkening streets into grey silhouettes.
- Natural night walls: building facades preserve their natural tones and textures after dark, with subtle moon and sky highlights along rooflines and warm light spilling from streets onto lower storeys.
- Ground lighting harmony: public squares, plazas and parks take the ground's night grade, and receive building shadows under midday sun.
- Atmosphere: aerial haze and twilight transitions blend smoothly, with no harsh lines across the sky, horizon or sea.

### Building variety

- Fewer duplicates: the building generator checks visual appearance (facades, materials, and rooflines) rather than internal indices, preventing identical buildings from appearing on neighbouring lots.
- New tower shapes: high-rise lots feature setbacks, podium-and-slab designs, L-shaped footprints, twin towers, and curved oval forms with parapets.
- Less glass: glass and metal curtain-wall towers are capped at 45% of any district, ensuring a natural mix of brick, stone, and classical masonry.
- Varied rooftops: diverse architectural crowns, terraces, and mechanical plants replace repetitive rooftop pools.
- Signature towers: unique landmark high-rises appear at most once per district.

### People and streets

- Natural animation: residents walk with realistic gait cycles (including children hopping and seniors walking with a cane) and varied idle animations—standing, chatting, sitting on benches, reading, drinking, waving, and playing.
- Jobs and routines: residents travel to real jobs, with active construction crews on scaffolds, woodcutters, park gardeners, street maintenance crews, and sidewalk sweepers.
- Seamless travel: pedestrians step through doorways, joggers run across town, and transit riders walk to stations, wait on platforms, board trains, and alight at their destinations.
- Life behind windows: nineteen distinct interior scenes animate lit rooms after dusk (flickering televisions, cooking, dining, reading under lamps, desk work, cats and dogs on sills, house plants, and late-night bedtime lamps) on staggered schedules.

### Seasons, calendar and weather

- Real-world calendar: the city follows your local calendar, including national public holidays, regional school terms, daylight saving time shifts, and weekend shopping patterns.
- Local seasons and phenology: foliage changes follow local climate data, featuring spring blossoms, summer greenery, autumn leaf turning, falling petals on paths and water, and winter snowfall that whitens tree canopies and bare branches.
- Dynamic weather: every standard weather condition—clear skies, drizzle, heavy rain, thunderstorms, fog, and snow—with wind affecting cloud drift, chimney smoke, and water ripples.

### Nature and wildlife

- Local wildlife: birds fly overhead in seasonal flocks and evening murmurations; waterfowl swim on rivers, lakes, and harbor channels; swifts fly low on summer evenings.
- Living landscapes: unused open ground gradually rewilds with saplings, wildflowers, snags, and expanding woods.

### Waterways, ports and aircraft

- Living water: rivers feature depth shelves, darker central channels, foam around bridge piers, and surface streaks following the current.
- Working ports: passenger ferries, fishing vessels, tugs, and pilot boats operate on regular timetables and obey maritime navigation rules.
- Aviation: airfields grow from unpaved rural strips into regional and international airports with runways, taxiways, terminals, and hangars.
- Aircraft variety: ten aircraft types across 27 liveries at true scale—from light single-engine planes, crop dusters, and seaplanes to regional jets, turboprops, wide-body airliners, and banner planes—flying realistic approach and departure routes.

### Railway

- Era-accurate trains: steam, diesel, and electric locomotives and carriages redrawn at true scale with authentic liveries, realistic coupling gaps, and bogie articulation.
- Growing rail network: rail lines expand with town age, gaining double track, passing loops, passenger stations, freight sidings, overhead electrification, and live multi-aspect signals.
- Rail bridges: tracks cross water on dedicated railway bridge decks.

### Emergencies

- Full incident response: incidents trigger emergency calls, dispatch, audible sirens, vehicles pulling over to yield, traffic signals pre-empting to green, cordoned scenes with cones and tape, attending responders, and scene clean-up.
- Catastrophe ending: a rare nuclear ending joins the spectacle roster, featuring sirens, a blinding flash, a rising mushroom cloud, shockwave, and ash fallout.

### Themed worlds

- Seven original themed world styles can be rolled for newly founded settlements (about one in seven worlds), each with custom architecture, styling, and atmosphere:
  - *Fantasy Kingdom:* castle towns, windmills, great trees, stone walls, and warm lantern-lit evenings.
  - *Neon Megacity:* high-density towers with glowing signage, holographic billboards, and flying vehicles on sky corridors.
  - *Steampunk City:* Victorian brick and stone masonry, mansard roofs, belfry clock towers, gasworks, and airship mooring masts.
  - *Resettled Ruins:* weathered reclaimed architecture with salvage markets, scrap yards, rooftop scaffolding, and fire-barrel gatherings.
  - *Walled City, Adventure Realm, and Frontier Town.*

### Speed and smoothness

- Multi-threaded rendering: scene assembly time cut in half (from ~15 ms down to ~6 ms), keeping frame pacing smooth and responsive.
- Sliced window repaints: evening window updates are spread across successive frames in 1–4 ms slices, eliminating the visual freeze during lighting changes.
- Smooth movement: pedestrians and vehicles move continuously every frame rather than pausing and leaping forward.
- Natural turns: vehicles turn along smooth bezier arcs with continuous heading interpolation; boats, aircraft taxis, and U-turns make realistic curves without sudden snaps.
- Curb glide: pedestrians smoothly step between sidewalks and crosswalks without teleporting.
- Low memory use: sprite allocations are promptly released back to the operating system after lighting transitions.

### Fixes

- Traffic flow: resolved junction deadlocks where queued traffic could block intersecting streets or trap emergency responders.
- Downtown signs: fixed floating numbered cards appearing in mid-air over downtown towers; signs now anchor securely to facades.
- Horizon in rain: eliminated bright cyan lines breaking through overcast horizons during rain and snow.
- Night coast: removed the artificial pale horizontal band across ocean water at night.
- Snow and foliage: snow cover now properly strips or whitens autumn tree canopies.
- Tundra start: worlds founded in tundra regions now correctly start with buildings and population.
- World generation: distinct landform recipes (mountains, canyons, coast, delta, plains) now generate unique terrain geometry from the same seed.
- Dusk and weather redraws: fixed tower tops briefly disappearing or showing flat walls during weather shifts and dusk transitions.
- Alignment: tram roofs sit squarely on tram bodies, and lighthouse lanterns align with their towers.
- Crossing safety: cars no longer stop directly across level crossings.
- Schoolyards: break yards now properly wrap around school premises rather than spilling into streets.
- Vehicle queues: car-wash queues no longer place vehicles on top of one another.
- Stability: fixed rare crashes on swamp biomes, during rebirth events, and on long-running cities past 70 days.

### Platform support

- Linux: consistent wallpaper display across KDE Plasma, GNOME (Wayland and X11), XFCE, MATE, and wlroots compositors. Available as `.deb`, `.rpm`, AUR package, or standalone tarball.
- Automatic background updates: checks for new GitHub releases, validates SHA256 checksums, and applies updates seamlessly on next launch with automatic rollback on error.

### Your existing city

- Saves upgrade automatically to the new format with all roads, buildings, and citizens intact.
- Existing worlds retain their original landforms and styles without being altered.
- Worlds live approximately one week of real time (5 to 9 days) across all game paces.
- Citizens and traffic move at real-world speeds regardless of the selected simulation pace.

### Installing and updating

**Windows 11:**
1. Download `Citylive2-Setup-0.4.0.exe` below.
2. Run the installer. **Windows SmartScreen may show "Windows protected your PC"** because the application is not code-signed (code-signing certificates require paid developer credentials). Click **More info**, then click **Run anyway**.
3. Choose your install options (start with Windows is enabled by default) and complete setup. Citylive 2 runs in your system tray and sets your desktop wallpaper.
- Portable version: download `Citylive2-0.4.0-windows-x64.zip`, extract it to any folder, and launch `citylive.exe`.

**Linux (x86_64):**
- One-line install or update:
  ```sh
  curl -fsSL https://raw.githubusercontent.com/Deluxescout1/citylive-2/main/install.sh | sh
  ```
- Packages: `citylive-2_0.4.0_amd64.deb` is available below for Debian/Ubuntu systems, or unpack `citylive-2-0.4.0-linux-x86_64.tar.gz`.
- KDE Plasma users can build the native wallpaper plugin during setup (requires standard Qt6 and CMake packages).

**Automatic updates:**
If you installed via the Windows setup or Linux install script, Citylive 2 checks for updates automatically in the background every six hours. When an update is ready, it verifies its checksum and applies it the next time the app starts. You can toggle automatic updates or check manually in **Citylive 2 Settings**.

## [0.3.0] - 2026-11-16

- True scale: buildings, trees, roads and vehicles are drawn at their real size next to the people, with painted hill
  roads, haze that follows height and weather, and land that runs out to the far fields instead of a fog wall.
- Colourful buildings with three times as many designs: richer facades and roofs, varied rooftop solar and plant, no
  identical neighbours.
- Residents with jobs: everyone works at a real building, shifts make the rush hours, and the people on the streets
  are residents on real trips (to work, lunch, shops, school, a walk with the dog) at a realistic number.
  Offices and works have their own car parks, and drivers walk from their car to the door. Window lights follow who
  is home and who is at work.
- An economy: businesses earn and pay wages, close or expand, households pay rent, districts rise and decline, and a
  city budget pays for the services.
- Aircraft: airliners in several liveries, regional jets and turboprops, light planes, crop dusters over the fields,
  seaplanes, banner planes, freighters and business jets, on a timetable that grows with the airport.
- Night: a glow over a big city that fades with distance, a dim grey cloud base on overcast nights, darker ground by
  moonlight, moon glints on water, and fence shadows.
- Faster evenings: dusk and night frames cost about half what they did.
- Fixes: crash responders are no longer blocked by the traffic queue they were sent to.

## [0.2.0] - 2026-11-13

First public release.

- A living isometric pixel-art city on your desktop: it founds a settlement, grows it through the ages, and has
  seasons, weather, day and night, the real sun, moon and stars, holidays, wildlife, traffic and trains.
- Windows 11: a native wallpaper that sits behind the icons on every monitor, with a tray icon, pause while a
  full-screen app is in front, and a per-user installer (Start menu, optional start with Windows, uninstaller).
- Linux: KDE Plasma (through a native wallpaper module), GNOME, X11 and wlroots compositors, installed per user
  with a systemd user service by `install.sh`, or system-wide from the `.deb`.
- Location: the operating system's location service (Windows, GeoClue), then a free IP lookup, then the place you
  type in the settings window. Weather comes from Open-Meteo.
- Settings window with a live preview, a place search, and personal dates.
- Automatic updates: the program looks at the GitHub releases at start and every six hours, downloads a newer
  version in the background, checks it against the release's `SHA256SUMS`, and installs it the next time it starts.
  It can be turned off in the settings.
- Light on the machine: a load governor lowers the frame rate and detail while the computer is busy, and drawing a
  frame at 7040x1440 takes about 5 ms.
- Buildings sit on their lots and draw in the right order, so nothing in front is hidden behind something farther back.
