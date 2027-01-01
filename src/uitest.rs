//! Pilotage par script (EXPLORER_RS_SCRIPT), sans toucher a la vraie souris.
//! Compile seulement avec `--features uitest`.
use crate::app::Act;
use crate::shell::chrome;
use eframe::egui::*;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// Mesures d'un scenario : delais d'affichage et duree des images.
#[derive(Default)]
pub struct Perf {
    label: String,
    start: Option<Instant>,
    frames: Vec<f32>,
    shown: Option<f32>,
    listed: Option<f32>,
    icons: Option<f32>,
}

impl Perf {
    pub fn begin(&mut self, label: &str, ago: Duration) {
        *self = Perf { label: label.into(), start: Instant::now().checked_sub(ago), ..Default::default() };
    }
    pub fn frame(&mut self, took: Duration, shown: bool, listed: bool, pending: usize) {
        let Some(s) = self.start else { return };
        let at = s.elapsed().as_secs_f32() * 1000.0;
        self.frames.push(took.as_secs_f32() * 1000.0);
        if shown {
            self.shown.get_or_insert(at);
        }
        if listed {
            self.listed.get_or_insert(at);
            if pending == 0 {
                self.icons.get_or_insert(at);
            }
        }
    }
    pub fn end(&mut self) {
        self.start = None;
        self.frames.sort_by(f32::total_cmp);
        let n = self.frames.len();
        let q = |k: f32| self.frames.get(((n as f32 * k) as usize).min(n.saturating_sub(1))).copied().unwrap_or(0.0);
        let o = |x: Option<f32>| x.map_or("-".into(), |x| format!("{x:.0}"));
        crate::log::write(&format!("PERF {} visible={} complet={} icones={} images={n} med={:.1} p99={:.1} max={:.1}", self.label, o(self.shown), o(self.listed), o(self.icons), q(0.5), q(0.99), q(1.0)));
    }
}

/// Temps ecoule depuis la creation du processus.
pub fn process_age() -> Duration {
    use windows::Win32::{Foundation::FILETIME, System::Threading::*};
    let (mut c, mut a, mut b, mut d) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut a, &mut b, &mut d) };
    let t = (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64;
    Duration::from_nanos(crate::shell::util::now_filetime().saturating_sub(t) * 100)
}

pub struct Script {
    pub perf: Perf,
    lines: std::collections::VecDeque<String>,
    wait: Instant,
    pos: Pos2,
    events: Vec<Event>,
    mods: Modifiers,
    /// Relachement differe d'une image, comme une vraie souris.
    later: Vec<Event>,
}

impl Script {
    pub fn load() -> Self {
        let s = std::env::var_os("EXPLORER_RS_SCRIPT").and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let mut perf = Perf::default();
        perf.begin("demarrage", process_age());
        Script {
            perf,
            lines: s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect(),
            wait: Instant::now() + Duration::from_millis(1500),
            pos: pos2(0.0, 0.0),
            events: vec![],
            mods: Modifiers::NONE,
            later: vec![],
        }
    }

    pub fn input(&mut self, raw: &mut RawInput) {
        if self.lines.is_empty() && self.events.is_empty() && self.later.is_empty() {
            return;
        }
        // La vraie souris ne doit pas perturber le scenario.
        raw.events.clear();
        raw.focused = true;
        raw.events.push(Event::ModifiersChanged(self.mods));
        raw.events.append(&mut self.events);
        self.events = std::mem::take(&mut self.later);
    }

    fn button(&mut self, b: PointerButton) {
        let ev = |pressed| Event::PointerButton { pos: self.pos, button: b, pressed, modifiers: self.mods };
        self.events.push(Event::PointerMoved(self.pos));
        self.events.push(ev(true));
        self.later.push(ev(false));
    }

    pub fn step(&mut self, ctx: &Context) -> Option<Act> {
        if self.lines.is_empty() {
            return None;
        }
        ctx.request_repaint();
        if Instant::now() < self.wait || !self.events.is_empty() || !self.later.is_empty() {
            return None;
        }
        self.wait = Instant::now() + Duration::from_millis(60);
        let l = self.lines.pop_front()?;
        let (cmd, arg) = l.split_once(' ').unwrap_or((&l, ""));
        let nums: Vec<f32> = arg.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if let [x, y, ..] = nums[..]
            && cmd != "drag"
        {
            self.pos = pos2(x, y);
        }
        match cmd {
            "wait" => self.wait = Instant::now() + Duration::from_millis(arg.parse().unwrap_or(500)),
            "move" => self.events.push(Event::PointerMoved(self.pos)),
            "click" => self.button(PointerButton::Primary),
            "rclick" => self.button(PointerButton::Secondary),
            "mclick" => self.button(PointerButton::Middle),
            "down" | "up" => {
                self.events.push(Event::PointerMoved(self.pos));
                self.events.push(Event::PointerButton { pos: self.pos, button: PointerButton::Primary, pressed: cmd == "down", modifiers: self.mods });
            }
            "dbl" => {
                self.button(PointerButton::Primary);
                self.lines.push_front(format!("click {} {}", self.pos.x, self.pos.y));
                self.wait = Instant::now();
            }
            "wheel" => self.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, arg.parse().unwrap_or(-3.0)),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: self.mods,
            }),
            "mods" => {
                self.mods = Modifiers { ctrl: arg.contains("ctrl"), shift: arg.contains("shift"), alt: arg.contains("alt"), mac_cmd: false, command: arg.contains("ctrl") };
            }
            "key" => {
                if let Some(key) = Key::from_name(arg) {
                    for pressed in [true, false] {
                        self.events.push(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: self.mods });
                    }
                }
            }
            "text" => self.events.push(Event::Text(arg.into())),
            "clip" => {
                let k = match arg {
                    "copy" => chrome::K_COPY,
                    "cut" => chrome::K_CUT,
                    "paste" => chrome::K_PASTE,
                    "delete" => chrome::K_DELETE,
                    _ => 0,
                };
                chrome::KEYS.fetch_or(k, Relaxed);
            }
            "size" => ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(nums[0], nums[1]))),
            // « timed nom commande » : mesure a partir de cette commande.
            "timed" => {
                let (label, cmd) = arg.split_once(' ').unwrap_or((arg, "wait 0"));
                self.perf.begin(label, Duration::ZERO);
                self.lines.push_front(cmd.into());
                self.wait = Instant::now();
                return self.step(ctx);
            }
            "end" => self.perf.end(),
            "back" => return Some(Act::Back),
            "go" => return Some(Act::Go(crate::loc::Loc::from_key(arg))),
            "tab" => return Some(Act::Tab(crate::loc::Loc::from_key(arg))),
            "undo" => return Some(Act::Undo),
            "skin" => return crate::ui::theme::SKINS.iter().find(|s| s.0 == arg).map(|s| Act::Skin(s.0)),
            "view" => {
                use crate::fs::Mode::*;
                let v = [Huge, Large, Medium, Small, List, Details, Tiles, Content];
                return v.get(nums[0] as usize).map(|m| Act::View(*m));
            }
            "act" => {
                use crate::settings::Pane;
                return Some(match arg {
                    "preview" => Act::TogglePane(Pane::Preview),
                    "details" => Act::TogglePane(Pane::Details),
                    "zip" => Act::Zip,
                    "unzip" => Act::Unzip,
                    "all" => Act::All,
                    "props" => Act::Props,
                    "classic" => Act::Classic(self.pos),
                    "open" => Act::Open,
                    "up" => Act::Up,
                    "checks" => Act::Checkboxes,
                    "compact" => Act::Compact,
                    "settings" => Act::Settings,
                    "update" => Act::Update,
                    "dual" => Act::Set(crate::app::Opt::Dual),
                    "tree" => Act::Set(crate::app::Opt::Tree),
                    "sizes" => Act::Set(crate::app::Opt::Sizes),
                    "dots" => Act::Set(crate::app::Opt::Dots),
                    "bysize" => Act::Sort(crate::fs::Key::Size),
                    _ => Act::Nop,
                });
            }
            "panic" => return Some(Act::Panic),
            "max" => ctx.send_viewport_cmd(ViewportCommand::Maximized(true)),
            "unmax" => ctx.send_viewport_cmd(ViewportCommand::Maximized(false)),
            // Une seule fois : la relance rejoue le meme script.
            "abort" => {
                let mark = std::path::PathBuf::from(std::env::var_os("EXPLORER_RS_SCRIPT").unwrap_or_default()).with_extension("fait");
                if !mark.exists() {
                    let _ = std::fs::write(mark, "");
                    std::process::abort();
                }
            }
            "shot" => {
                let path = arg.to_string();
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(move |img| save(&path, &img))));
                self.wait = Instant::now() + Duration::from_millis(250);
            }
            "quit" => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => crate::log::write(&format!("script : commande inconnue {l}")),
        }
        None
    }
}

fn save(path: &str, img: &ColorImage) {
    let Ok(f) = std::fs::File::create(path) else { return };
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), img.resolution()[0] as u32, img.resolution()[1] as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
    if let Ok(mut w) = e.write_header() {
        let _ = w.write_image_data(&data);
    }
}
