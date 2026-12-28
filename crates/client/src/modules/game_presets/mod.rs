mod export;
mod format;
mod import;
mod journal;
mod kept;
mod library;
mod look;
mod preview;
mod script;
mod settings;
mod stock;
mod texts;
mod views;
mod window;

use std::borrow::Cow;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::task::Poll;

use assets::gamedata::{Gamedata, color_index};
use framework::{Manifest, Module, ModuleDef};
use glam::DVec3;
use proto::messages::WiredKind;
use proto::wire::Reader;
use render::Quad;
use ui::window::Window;

use self::export::{Capture, Captured};
use self::format::{Preset, ReadError};
use self::import::{Order, Report};
use self::journal::{Journal, trouble};
use self::kept::Kept;
use self::library::{Contents, Library, News, Row, is_name, parents, split, within};
use self::look::{Kinds, RoomLook};
use self::preview::Preview;
use self::script::{Job, Message};
use self::stock::{Need, Source, Stock};
use self::texts::{Texts, fill, for_language};
use self::window::{Click, Controls, FOLDER_MENU, FolderChoice, ICON_SIDE, PREVIEW, PresetsWindow, SOURCE_MENU, Side};
use crate::additions::{AdditionUse, PLUGINS_LINK, PRESETS, PRESETS_ADDITION, PRESETS_ICON, PRESETS_LINK, ToolbarAddition};
use crate::host::{Client, Ctx, Event, Focus, Frame};
use crate::imaging::furni_image::FurniImages;
use crate::modules::client_plugins::manager::language;
use crate::modules::game_furni::actions;
use crate::scene::area_selection::{Area, Highlight, Owner, Phase};
use crate::scene::placement::{GhostFurni, PresetGhost, degrees};
use crate::search::fuzzy::{self, Query};
use crate::session::notification::{Notification, NotificationStyle};
use crate::windows::dialog::{Caret, show_input};
use crate::windows::dropdown::DropPopup;
use crate::windows::{WindowPainter, panel};

const NAME: &str = "game_presets";
const SEARCH: &str = "presets_search";
const NEW_NAME: &str = "new_name";
const FOLDER_NAME: &str = "folder_name";
const PICKER: &str = "presets_picker";
const PICKER_TOP: i32 = 60;
const LOGS: &str = "presets-logs";
const HUSH_S: f64 = 3.0;

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    PickingRoot,
    PickingDrop,
    PickingArea(String),
    Building(Job<Result<Report, String>>),
    Capturing(String, Job<Result<Captured, String>>),
}

#[derive(Default)]
pub struct Presets {
    texts: &'static Texts,
    view: Option<PresetsWindow>,
    drag: panel::Drag,
    library: Option<Library>,
    contents: Contents,
    rows: Vec<Row>,
    kept: Kept,
    popup: Option<DropPopup>,
    ghost: Option<Rc<[GhostFurni]>>,
    preview: Preview,
    images: FurniImages,
    picker: Option<Window>,
    search: String,
    new_name: String,
    folder_name: String,
    is_naming_folder: bool,
    chosen: Option<String>,
    preset: Option<Rc<Preset>>,
    needs: Vec<Need>,
    counted: Option<(u32, Source)>,
    stock: Stock,
    kinds: Option<Rc<Kinds>>,
    side: Side,
    journal: Journal,
    step: Step,
    line: String,
    is_reading: bool,
    hush_until: f64,
}

impl ModuleDef<Client> for Presets {
    const MANIFEST: Manifest = Manifest::new(NAME)
        .views(views::VIEWS)
        .describe("Presets: saves the furni and the wired of a room to a file and builds them again")
        .deps(&["game_room", "game_furni"])
        .packets(&["FurniList", "FurniListAddOrUpdate", "FurniListRemove", "FurniListRemoveMultiple", "FurniListInvalidate"])
        .autoload(902)
        .guards()
        .layer(120);
}

fn folder(ctx: &Ctx, name: &str) -> PathBuf {
    ctx.state.settings.plugins_dir.clone().unwrap_or_default().join(name)
}

fn send(ctx: &mut Ctx, messages: Vec<Message>) {
    for (name, body) in messages {
        ctx.bus.outbox.send_body(name, &body);
    }
}

fn ghost_of(preset: &Preset) -> Rc<[GhostFurni]> {
    let furni = preset.furni.iter().map(|furni| GhostFurni {
        class: furni.class_name.clone(),
        offset: DVec3::new(furni.location.x.into(), furni.location.y.into(), furni.location.z),
        direction: degrees(furni.rotation),
        state: furni.state.as_deref().and_then(|state| state.trim().parse().ok()).unwrap_or(0),
    });
    furni.collect()
}

fn tile(text: &str) -> Option<(i32, i32)> {
    let (x, y) = text.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn reason(texts: &texts::Window, error: &io::Error, name: &str) -> String {
    match error.kind() {
        io::ErrorKind::AlreadyExists => fill(texts.exists, &[("name", &name)]),
        io::ErrorKind::PermissionDenied => texts.no_access.into(),
        _ => fill(texts.not_saved, &[("why", error), ("name", &name)]),
    }
}

impl Presets {
    fn is_busy(&self) -> bool {
        !matches!(self.step, Step::Idle)
    }

    fn say(&mut self, line: impl Into<String>) {
        self.line = line.into();
        self.is_reading = false;
    }

    fn tell(&mut self, ctx: &mut Ctx, line: String) {
        log::info!("presets: {line}");
        ctx.emit(Event::Notify(Notification::new(line.clone(), NotificationStyle::Info).link(PRESETS_LINK)));
        self.line = line;
    }

    fn library(&mut self, ctx: &Ctx) -> &Library {
        self.library.get_or_insert_with(|| Library::open(folder(ctx, PRESETS), folder(ctx, LOGS)))
    }

    fn open(&mut self, ctx: &mut Ctx) {
        if let Some(view) = &self.view {
            return ctx.state.ui.activate(view.window.id());
        }
        self.texts = for_language(language(ctx.state));
        self.view = PresetsWindow::open(ctx.state, self.texts);
        self.library(ctx).list();
        if self.line.is_empty() {
            self.say(self.texts.window.reading_folder);
            self.is_reading = true;
        }
        self.sort(true);
        self.show_chosen();
        if let Some(view) = &mut self.view {
            view.show_settings(&self.kept.settings);
        }
    }

    fn close(&mut self, ctx: &mut Ctx) {
        self.view = None;
        self.popup = None;
        self.is_naming_folder = false;
        self.drag.release();
        if ctx.state.focus.as_ref().is_some_and(|focus| focus.owner == NAME) {
            ctx.state.focus = None;
        }
    }

    fn sort(&mut self, from_the_top: bool) {
        let mut query = Query::new(&self.search);
        self.rows = if self.search.trim().is_empty() {
            self.contents.rows(&self.kept.open)
        } else {
            let entries = self.contents.entries.iter().enumerate();
            let mut ranked: Vec<_> =
                entries.filter_map(|(index, entry)| Some((query.find_in([entry.name.as_str()], [])?, index))).collect();
            fuzzy::keep_best(&mut ranked);
            ranked.sort_by_key(|(rank, _)| *rank);
            ranked.into_iter().map(|(_, index)| Row::Found(index)).collect()
        };
        if let Some(view) = &mut self.view {
            view.show_presets(self.rows.len(), from_the_top);
        }
    }

    fn keep(&self, ctx: &Ctx) {
        self.kept.save(ctx.state.settings.cache_dir.as_deref());
    }

    fn unfold(&mut self, ctx: &Ctx, folder: &str) {
        let closed: Vec<_> = parents(folder).filter(|folder| !self.kept.open.contains(*folder)).map(str::to_owned).collect();
        if !closed.is_empty() {
            self.kept.open.extend(closed);
            self.keep(ctx);
        }
    }

    fn click_row(&mut self, ctx: &Ctx, at: usize) {
        match self.rows.get(at) {
            Some(Row::Folder { name, .. }) => {
                let name = name.clone();
                if !self.kept.open.remove(&name) {
                    self.kept.open.insert(name);
                }
                self.keep(ctx);
                self.sort(false);
            }
            Some(&(Row::Preset { index, .. } | Row::Found(index))) if !self.is_busy() => {
                if let Some(name) = self.contents.entries.get(index).map(|entry| entry.name.clone()) {
                    self.choose(ctx, name);
                }
            }
            _ => {}
        }
    }

    fn choose(&mut self, ctx: &Ctx, name: String) {
        self.library(ctx).read(&name);
        self.chosen = Some(name);
        self.is_naming_folder = false;
        (self.preset, self.ghost, self.counted) = (None, None, None);
        self.preview.show(None);
        self.needs.clear();
        self.show_chosen();
    }

    fn move_to(&mut self, ctx: &mut Ctx, folder: &str) {
        self.is_naming_folder = false;
        let Some(from) = self.chosen.clone() else { return };
        let folder = folder.trim().trim_matches('/');
        let folder = self.contents.known_folder(folder).unwrap_or(folder);
        let to = within(folder, split(&from).1);
        if to == from {
            return;
        }
        if !is_name(&to) {
            self.say(self.texts.window.bad_name);
        } else if self.contents.entry(&to).is_some() {
            self.say(reason(&self.texts.window, &io::ErrorKind::AlreadyExists.into(), &to));
        } else {
            self.library(ctx).carry(from, to);
        }
    }

    fn show_chosen(&mut self) {
        let texts = &self.texts.window;
        let facts = match (&self.chosen, &self.preset) {
            (Some(_), Some(preset)) => {
                let (width, length) = preset.size();
                fill(
                    texts.facts,
                    &[("furni", &preset.furni.len()), ("wired", &preset.wired.count()), ("width", &width), ("length", &length)],
                )
            }
            (Some(_), None) => texts.reading_preset.into(),
            (None, _) => String::new(),
        };
        if let Some(view) = &mut self.view {
            view.describe(self.chosen.as_deref().unwrap_or(texts.choose_preset), &facts);
            view.show_folders(&self.contents.folders, self.chosen.as_deref());
            view.mark_chosen();
            view.show_needs(self.needs.len());
        }
    }

    fn follow_library(&mut self, ctx: &mut Ctx) {
        let texts = &self.texts.window;
        while let Some(news) = self.library.as_ref().and_then(Library::news) {
            match news {
                News::Worked(took) => ctx.state.additions.presets_elsewhere += took,
                News::Listed(Ok(contents)) => {
                    self.contents = contents;
                    if self.is_reading {
                        let count = self.contents.entries.len();
                        self.say(fill(texts.in_folder, &[("count", &count), ("folder", &folder(ctx, PRESETS).display())]));
                    }
                    self.sort(false);
                    if let Some(view) = &mut self.view {
                        view.show_folders(&self.contents.folders, self.chosen.as_deref());
                    }
                }
                News::Listed(Err(e)) => self.say(reason(texts, &e, PRESETS)),
                News::Read { name, preset } if self.chosen.as_ref() == Some(&name) => {
                    match preset {
                        Ok(preset) => {
                            self.ghost = Some(ghost_of(&preset));
                            self.preview.show(self.ghost.clone());
                            self.preset = Some(Rc::from(preset));
                        }
                        Err(e) => {
                            self.chosen = None;
                            let why = match e {
                                ReadError::Unreadable(why) => why,
                                ReadError::TooFar(furni) => fill(texts.too_far, &[("furni", &furni)]),
                            };
                            self.say(fill(texts.not_read, &[("why", &why), ("name", &name)]));
                        }
                    }
                    self.show_chosen();
                }
                News::Read { .. } => {}
                News::Written { name, result: Ok(()) } => {
                    self.new_name.clear();
                    if ctx.state.focus.as_ref().is_some_and(|focus| focus.is(NAME, NEW_NAME)) {
                        ctx.state.focus = None;
                    }
                    self.tell(ctx, fill(texts.saved, &[("name", &name)]));
                    self.unfold(ctx, split(&name).0);
                    self.library(ctx).list();
                    self.choose(ctx, name);
                }
                News::Written { name, result: Err(e) } => self.tell(ctx, reason(texts, &e, &name)),
                News::Moved { from, to, result: Ok(()) } => {
                    let (folder, title) = split(&to);
                    let moved = if folder.is_empty() { texts.moved_out } else { texts.moved };
                    self.say(fill(moved, &[("folder", &folder), ("name", &title)]));
                    self.unfold(ctx, folder);
                    if self.chosen.as_ref() == Some(&from) {
                        self.chosen = Some(to);
                    }
                    self.library(ctx).list();
                    self.show_chosen();
                }
                News::Moved { from, result: Err(e), .. } => self.say(reason(texts, &e, &from)),
            }
        }
    }

    fn kinds(&mut self, ctx: &Ctx) -> Option<Rc<Kinds>> {
        if self.kinds.is_none() {
            self.kinds = ctx.state.boot.as_ref().map(|boot| Rc::new(Kinds::of(&boot.gamedata.furnidata)));
        }
        self.kinds.clone()
    }

    fn count_needs(&mut self, ctx: &mut Ctx) {
        let Some(preset) = self.preset.clone() else { return };
        if self.kept.settings.source.needs_inventory() && self.stock.wants_loading(ctx.time()) {
            let request = if ctx.state.room.is_some() { "RequestFurniInventory" } else { "RequestFurniInventoryWhenNotInRoom" };
            ctx.send(request, |_| {});
        }
        let counted = Some((self.stock.revision(), self.kept.settings.source));
        if self.counted == counted || self.is_busy() {
            return;
        }
        let Some(kinds) = self.kinds(ctx) else { return };
        self.counted = counted;
        self.needs = stock::needs(&preset, &kinds, self.stock.shelf(), self.kept.settings.source);
        if let Some(view) = &mut self.view {
            view.show_needs(self.needs.len());
        }
    }

    fn missing(&self) -> usize {
        self.needs.iter().map(|need| need.missing).sum()
    }

    fn trouble(&self, ctx: &Ctx) -> Option<&'static str> {
        let (state, texts) = (&*ctx.state, &self.texts.window);
        if self.is_busy() {
            Some(texts.busy)
        } else if !state.room.as_ref().is_some_and(|room| room.is_ready()) {
            Some(texts.no_room)
        } else if state.is_play_testing() {
            Some(texts.test_mode)
        } else {
            None
        }
    }

    fn may_start_picking(&mut self, ctx: &mut Ctx) -> bool {
        let is_ours = ctx.state.area_selection.activate(Owner::Presets, Highlight::Blue);
        if is_ours {
            ctx.state.area_selection.start_selecting();
        } else {
            self.say(self.texts.window.area_taken);
        }
        is_ours
    }

    fn import(&mut self, ctx: &mut Ctx, root: Option<(i32, i32)>) {
        let texts = &self.texts.window;
        let trouble = self.trouble(ctx).or_else(|| match () {
            () if self.preset.is_none() => Some(texts.no_preset),
            () if !actions::controls_room(ctx.state) => Some(texts.no_rights),
            () if self.kept.settings.source.needs_inventory() && !self.stock.is_loaded() => Some(texts.loading_inventory),
            () if self.missing() > 0 && !self.kept.settings.skips_missing => Some(texts.missing_red),
            () => None,
        });
        if let Some(trouble) = trouble {
            self.open(ctx);
            return self.say(trouble);
        }
        match root {
            Some(root) => self.build(ctx, root),
            None if self.may_start_picking(ctx) => {
                self.step = Step::PickingRoot;
                self.say(texts.pick_root);
            }
            None => {}
        }
    }

    fn drop(&self, ctx: &Ctx) -> Option<(i32, i32)> {
        self.kept.drops.get(&ctx.state.room.as_ref()?.room_id).copied()
    }

    fn set_drop(&mut self, ctx: &Ctx, tile: Option<(i32, i32)>) {
        let Some(room_id) = ctx.state.room.as_ref().map(|room| room.room_id) else { return };
        match tile {
            Some(tile) => {
                self.kept.drops.insert(room_id, tile);
                self.say(fill(self.texts.window.drop_set, &[("x", &tile.0), ("y", &tile.1)]));
            }
            None => {
                self.kept.drops.remove(&room_id);
                self.say(self.texts.window.drop_unset);
            }
        }
        self.keep(ctx);
    }

    fn pick_drop(&mut self, ctx: &mut Ctx) {
        if let Some(trouble) = self.trouble(ctx) {
            self.say(trouble);
        } else if self.may_start_picking(ctx) {
            self.step = Step::PickingDrop;
            self.say(self.texts.window.pick_drop);
        }
    }

    fn build(&mut self, ctx: &mut Ctx, root: (i32, i32)) {
        let (Some(preset), Some(kinds)) = (self.preset.clone(), self.kinds(ctx)) else { return };
        let name = self.chosen.clone().unwrap_or_default();
        let log = &self.texts.log;
        self.journal = Journal::begin(split(&name).1);
        let room_id = ctx.state.room.as_ref().map_or(0, |room| room.room_id);
        self.journal.add(&fill(
            log.begins,
            &[("room", &room_id), ("furni", &preset.furni.len()), ("wired", &preset.wired.count()), ("name", &name)],
        ));
        for need in self.needs.iter().filter(|need| need.missing > 0) {
            self.journal.add(&trouble(&fill(
                log.missing,
                &[("count", &need.missing), ("all", &need.wanted), ("name", &format!("{} ({})", need.name, need.class))],
            )));
        }
        self.library(ctx).tidy_logs();
        self.side = Side::Log;
        let settings = self.kept.settings;
        let order = Order {
            texts: self.texts,
            preset,
            kinds,
            shelf: self.stock.shelf(),
            source: settings.source,
            root,
            drop: self.drop(ctx),
            skips_missing: settings.skips_missing,
            may_wire: ctx.state.wired_write(),
            sets_wired: settings.sets_wired,
            tile: settings.tile,
            pace: settings.pace,
            checks: settings.checks,
        };
        self.step = Step::Building(Job::new(|hand| import::build(hand, order)));
    }

    fn export(&mut self, ctx: &mut Ctx, is_whole_room: bool) {
        let name = self.new_name.trim().to_owned();
        let texts = &self.texts.window;
        let trouble = self.trouble(ctx).or_else(|| {
            if name.is_empty() {
                Some(texts.name_first)
            } else if !is_name(&name) {
                Some(texts.bad_name)
            } else {
                None
            }
        });
        if let Some(trouble) = trouble {
            self.open(ctx);
            ctx.state.focus = Some(Focus::new(NAME, NEW_NAME, self.new_name.clone()));
            return self.say(trouble);
        }
        let name = self.contents.destination(&name, self.chosen.as_deref());
        if is_whole_room {
            let (width, length) = ctx.state.room.as_ref().map_or((0, 0), |room| room.size());
            self.capture(ctx, name, Area { x: 0, y: 0, width, length });
        } else if self.may_start_picking(ctx) {
            self.step = Step::PickingArea(name);
            self.say(texts.drag_area);
        }
    }

    fn capture(&mut self, ctx: &mut Ctx, name: String, area: Area) {
        let Some(kinds) = self.kinds(ctx) else { return };
        let order =
            Capture { texts: &self.texts.jobs, area, kinds, may_read_wired: ctx.state.may_inspect_wired() || ctx.state.wired_write() };
        self.step = Step::Capturing(name, Job::new(|hand| export::capture(hand, order)));
    }

    fn stop(&mut self, ctx: &mut Ctx, line: &str) {
        match std::mem::take(&mut self.step) {
            Step::Idle => return,
            Step::PickingRoot | Step::PickingDrop | Step::PickingArea(_) => ctx.state.area_selection.deactivate(),
            Step::Building(mut job) => {
                let farewell = job.take_farewell();
                self.journal.add(&trouble(line));
                if ctx.state.room.is_some() {
                    send(ctx, farewell);
                }
            }
            Step::Capturing(..) => self.hush_until = ctx.time() + HUSH_S,
        }
        self.tell(ctx, line.to_owned());
    }

    fn follow_picking(&mut self, ctx: &mut Ctx) {
        let size = match (&self.step, &self.preset) {
            (Step::PickingRoot, Some(preset)) => Some(preset.size()),
            (Step::PickingDrop, _) => Some((1, 1)),
            (Step::PickingArea(_), _) => None,
            _ => return,
        };
        let selection = &mut ctx.state.area_selection;
        if !selection.is_owned_by(Owner::Presets) || selection.phase() == Phase::NotActive {
            self.step = Step::Idle;
            return self.say(self.texts.window.nothing_chosen);
        }
        if let Some(area) = selection.take_selected(Owner::Presets).filter(|area| area.width > 0 && area.length > 0) {
            selection.deactivate();
            return match std::mem::take(&mut self.step) {
                Step::PickingArea(name) => self.capture(ctx, name, area),
                Step::PickingDrop => self.set_drop(ctx, Some((area.x, area.y))),
                _ => self.build(ctx, (area.x, area.y)),
            };
        }
        if let (Some((width, length)), Some((x, y))) = (size, ctx.state.hover_tile) {
            selection.set_highlight(Area { x, y, width, length });
        }
    }

    fn show_ghost(&mut self, ctx: &mut Ctx) {
        ctx.state.preset_ghost = None;
        if !matches!(self.step, Step::PickingRoot) {
            return;
        }
        let (Some(preset), Some(furni), Some(room), Some((x, y))) = (&self.preset, &self.ghost, &ctx.state.room, ctx.state.hover_tile)
        else {
            return;
        };
        let (width, length) = preset.size();
        let tiles = (x..x + width).flat_map(|x| (y..y + length).map(move |y| (x, y)));
        let Some(base) = tiles.filter_map(|(x, y)| room.room_tile_height(x, y)).reduce(f64::min) else { return };
        let is_outside = |furni: &&format::PresetFurni| room.room_tile_height(x + furni.location.x, y + furni.location.y).is_none();
        let outside = preset.furni.iter().filter(is_outside).count();
        ctx.state.preset_ghost = Some(PresetGhost { furni: furni.clone(), at: DVec3::new(x.into(), y.into(), base) });
        let texts = &self.texts.window;
        self.line = texts.pick_root.into();
        if outside > 0 {
            self.line += &format!(" {}", fill(texts.outside_here, &[("count", &outside)]));
        }
    }

    fn show_picker(&mut self, ctx: &mut Ctx) {
        if !matches!(self.step, Step::PickingRoot | Step::PickingDrop | Step::PickingArea(_)) {
            self.picker = None;
            return;
        }
        if self.picker.is_none()
            && let Some(boot) = ctx.state.boot.clone()
        {
            let state = &mut *ctx.state;
            self.picker = state.views.window(PICKER, &boot.content.ui, &boot.gamedata.texts, &mut state.text, &[]);
            if let Some(picker) = &mut self.picker {
                picker.root.caption = self.texts.window.title.into();
                picker.caption("stop_button", self.texts.window.stop);
                picker.arrange();
                picker.center(state.screen.size());
                picker.origin.1 = PICKER_TOP;
                state.ui.activate(picker.id());
            }
        }
        if let Some(picker) = &mut self.picker {
            picker.caption("picker_text", self.line.as_str());
        }
    }

    fn follow_picker(&mut self, ctx: &mut Ctx, event: &Event) -> bool {
        let Some(picker) = &mut self.picker else { return false };
        match *event {
            Event::Press { x, y } => {
                self.drag.press(picker, &ctx.state.ui, x as i32, y as i32);
            }
            Event::Hover { x, y } => self.drag.hover(picker, x as i32, y as i32),
            Event::Release { .. } => self.drag.release(),
            Event::Click { x, y } => {
                let path = panel::clicked(picker, &ctx.state.ui, x as i32, y as i32);
                if path.is_some_and(|path| panel::is_close(&path) || matches!(Click::of(&path), Some(Click::Stop))) {
                    self.stop(ctx, self.texts.window.nothing_chosen);
                }
            }
            _ => {}
        }
        true
    }

    fn icons(&mut self, ctx: &mut Ctx, gamedata: &Gamedata) -> Vec<(String, Vec<Quad>)> {
        let Some(view) = &self.view else { return Vec::new() };
        let mut icons = Vec::new();
        for at in view.needs_in_sight() {
            let Some(need) = self.needs.get(at) else { break };
            let mut quads = Vec::new();
            self.images.icon(&mut ctx.state.assets, gamedata, &need.class, color_index(&need.class), [0.0; 2], &mut quads);
            preview::fit(&mut quads, [ICON_SIDE; 2]);
            icons.push((PresetsWindow::icon_name(at), quads));
        }
        icons
    }

    fn follow_switch(&mut self, ctx: &mut Ctx) {
        let is_off = ctx.state.additions.is_without_presets;
        if is_off && (self.view.is_some() || self.is_busy()) {
            self.stop(ctx, self.texts.window.stopped);
            self.close(ctx);
        }
        let is_active = self.view.is_some();
        let icon = || ToolbarAddition {
            id: PRESETS_ADDITION,
            image: PRESETS_ICON.into(),
            tip: self.texts.window.title.into(),
            count: 0,
            is_active,
        };
        ctx.state.additions.toolbar.set_presets((!is_off).then(icon));
    }

    fn follow_job(&mut self, ctx: &mut Ctx) {
        let now = ctx.time() * 1_000.0;
        let texts = self.texts;
        let done = match &mut self.step {
            Step::Building(job) => {
                let done = job.step(now, || RoomLook::of(ctx.state));
                self.line = job.line();
                for line in job.take_notes() {
                    self.journal.add(&line);
                }
                send(ctx, job.take_outgoing());
                match done {
                    Poll::Pending => None,
                    Poll::Ready(Ok(report)) => {
                        let text = report.text(&texts.jobs);
                        self.journal.add(&text);
                        Some((text, None))
                    }
                    Poll::Ready(Err(e)) => {
                        self.journal.add(&trouble(&e));
                        send(ctx, job.take_farewell());
                        Some((e, None))
                    }
                }
            }
            Step::Capturing(name, job) => {
                let done = job.step(now, || RoomLook::of(ctx.state));
                self.line = job.line();
                send(ctx, job.take_outgoing());
                match done {
                    Poll::Pending => None,
                    Poll::Ready(Ok(captured)) if captured.skips_wired && self.contents.entry(name).is_some() => {
                        Some((fill(texts.window.stays, &[("name", name)]), None))
                    }
                    Poll::Ready(Ok(captured)) => {
                        let line = if captured.skips_wired { texts.window.saved_without_wired } else { texts.window.saving };
                        Some((line.into(), Some((name.clone(), captured.preset))))
                    }
                    Poll::Ready(Err(e)) => Some((e, None)),
                }
            }
            _ => return,
        };
        ctx.bus.guarded = true;
        let Some((line, preset)) = done else { return };
        let was_capturing = matches!(self.step, Step::Capturing(..));
        self.step = Step::Idle;
        self.counted = None;
        if was_capturing {
            self.hush_until = ctx.time() + HUSH_S;
        }
        match preset {
            Some((name, preset)) => {
                self.say(line);
                self.library(ctx).write(name, preset);
            }
            None => self.tell(ctx, line),
        }
    }

    fn save_journal(&mut self, ctx: &Ctx) {
        let is_over = !matches!(self.step, Step::Building(_));
        if let Some((name, text)) = self.journal.unsaved(ctx.time(), is_over) {
            self.library(ctx).log(name, text);
        }
    }

    fn follow_link(&mut self, ctx: &mut Ctx, link: &str) {
        if ctx.state.additions.is_without_presets {
            let text = self.texts.window.turned_off.to_owned();
            return ctx.emit(Event::Notify(Notification::new(text, NotificationStyle::Info).link(PLUGINS_LINK)));
        }
        let mut parts = link.split('/');
        match (parts.next(), parts.next()) {
            (Some("open"), _) => self.open(ctx),
            (Some("import"), root) => self.import(ctx, root.and_then(tile)),
            (Some("export"), extent) => self.export(ctx, extent == Some("all")),
            (Some("stop"), _) => self.stop(ctx, self.texts.window.stopped),
            _ => {}
        }
    }

    fn click(&mut self, ctx: &mut Ctx, path: &[String]) {
        if panel::is_close(path) {
            return self.close(ctx);
        }
        match Click::of(path) {
            Some(Click::Search) => ctx.state.focus = Some(Focus::new(NAME, SEARCH, self.search.clone())),
            Some(Click::Name) => ctx.state.focus = Some(Focus::new(NAME, NEW_NAME, self.new_name.clone())),
            Some(Click::FolderName) => ctx.state.focus = Some(Focus::new(NAME, FOLDER_NAME, self.folder_name.clone())),
            Some(Click::Row(at)) => self.click_row(ctx, at),
            Some(Click::Settings) => self.side = self.side.toggled(Side::Settings),
            Some(Click::Log) => self.side = self.side.toggled(Side::Log),
            Some(Click::Menu(_) | Click::Drop | Click::DropAnywhere | Click::SkipMissing | Click::SetWired | Click::Usual)
                if self.is_busy() => {}
            Some(Click::Menu(menu)) => self.open_menu(ctx, menu),
            Some(Click::Drop) => self.pick_drop(ctx),
            Some(Click::DropAnywhere) => self.set_drop(ctx, None),
            Some(Click::SkipMissing) => {
                self.kept.settings.skips_missing ^= true;
                self.keep(ctx);
            }
            Some(Click::SetWired) => {
                self.kept.settings.sets_wired ^= true;
                self.keep(ctx);
            }
            Some(Click::Usual) => {
                self.kept.settings.reset();
                self.settle_settings(ctx);
            }
            Some(Click::Build) => self.import(ctx, None),
            Some(Click::Stop) => self.stop(ctx, self.texts.window.stopped),
            Some(Click::Area) => self.export(ctx, false),
            Some(Click::Room) => self.export(ctx, true),
            None => {}
        }
    }

    fn open_menu(&mut self, ctx: &mut Ctx, menu: &'static str) {
        let (Some(view), Some(boot)) = (&self.view, ctx.state.boot.clone()) else { return };
        let desktop = ctx.state.screen.size();
        self.popup = DropPopup::open(&boot.content.ui, &mut ctx.state.text, &view.window, menu, desktop);
    }

    fn pick(&mut self, ctx: &mut Ctx, menu: &str, option: usize) {
        let Some(view) = &mut self.view else { return };
        if menu == SOURCE_MENU {
            self.kept.settings.source = Source::ALL.get(option).copied().unwrap_or(self.kept.settings.source);
        } else if menu == FOLDER_MENU {
            match view.folder_choice(option) {
                FolderChoice::Known(folder) => self.move_to(ctx, &folder),
                FolderChoice::New => {
                    self.is_naming_folder = true;
                    self.folder_name.clear();
                    ctx.state.focus = Some(Focus::new(NAME, FOLDER_NAME, ""));
                    self.say(self.texts.window.folder_help);
                }
            }
            return;
        } else {
            self.kept.settings.pick(menu, option);
        }
        self.settle_settings(ctx);
    }

    fn settle_settings(&mut self, ctx: &Ctx) {
        self.keep(ctx);
        if let Some(view) = &mut self.view {
            view.show_settings(&self.kept.settings);
        }
    }

    fn follow_popup(&mut self, ctx: &mut Ctx, event: &Event) -> bool {
        let Some(popup) = &mut self.popup else { return false };
        match *event {
            Event::Hover { x, y } => popup.window.hover(x as i32, y as i32, false),
            Event::Wheel { steps, x, y } => panel::wheel(&mut popup.window, steps, x as i32, y as i32),
            Event::Click { x, y } => {
                let (menu, picked) = (popup.menu, popup.picked(x as i32, y as i32));
                self.popup = None;
                if let Some(option) = picked {
                    self.pick(ctx, menu, option);
                }
            }
            _ => return false,
        }
        true
    }

    fn follow_writing(&mut self, ctx: &Ctx) {
        let focus = ctx.state.focus.as_ref().filter(|focus| focus.owner == NAME);
        self.is_naming_folder &= focus.is_some_and(|focus| focus.field == FOLDER_NAME);
        let Some(focus) = focus else { return };
        match focus.field {
            NEW_NAME => self.new_name.clone_from(&focus.text),
            FOLDER_NAME => self.folder_name.clone_from(&focus.text),
            _ if focus.text != self.search => {
                self.search.clone_from(&focus.text);
                self.sort(true);
            }
            _ => {}
        }
    }
}

impl Module<Client> for Presets {
    fn load(&mut self, ctx: &mut Ctx) {
        self.kept = Kept::load(ctx.state.settings.cache_dir.as_deref());
    }

    fn unload(&mut self, ctx: &mut Ctx) {
        self.stop(ctx, self.texts.window.stopped);
        self.save_journal(ctx);
        ctx.state.preset_ghost = None;
        ctx.state.additions.toolbar.set_presets(None);
    }

    fn update(&mut self, ctx: &mut Ctx, _: f32) {
        if self.view.is_none() && !self.is_busy() {
            self.texts = for_language(language(ctx.state));
        }
        self.follow_library(ctx);
        self.follow_switch(ctx);
        self.follow_picking(ctx);
        self.show_ghost(ctx);
        self.show_picker(ctx);
        self.follow_job(ctx);
        self.save_journal(ctx);
        if self.view.is_some() {
            self.follow_writing(ctx);
            self.count_needs(ctx);
        }
    }

    fn packet(&mut self, _: &mut Ctx, name: &str, r: &mut Reader) {
        if let Err(e) = self.stock.take(name, r) {
            log::warn!("{name}: {e}");
        }
    }

    fn admits_packet(&mut self, ctx: &mut Ctx, name: &str, body: &mut Cow<[u8]>) -> bool {
        match &self.step {
            Step::Building(job) => job.hear(name, body),
            Step::Capturing(_, job) => job.hear(name, body),
            _ => ctx.time() >= self.hush_until || WiredKind::from_event(name).is_none(),
        }
    }

    fn admits_message(&mut self, _: &mut Ctx, name: &'static str, body: &mut Cow<[u8]>) -> bool {
        match &mut self.step {
            Step::Building(job) => job.admits(name, body),
            Step::Capturing(_, job) => job.admits(name, body),
            _ => true,
        }
    }

    fn event(&mut self, ctx: &mut Ctx, event: &Event) {
        match event {
            Event::ClientLink(link) => {
                if let Some(rest) = link.strip_prefix(PRESETS).and_then(|rest| rest.strip_prefix('/')) {
                    let rest = rest.to_owned();
                    self.follow_link(ctx, &rest);
                }
                return;
            }
            Event::Addition(AdditionUse::Icon(PRESETS_ADDITION)) => {
                return if self.view.is_some() { self.close(ctx) } else { self.open(ctx) };
            }
            Event::Submit { focus } if focus.is(NAME, FOLDER_NAME) => {
                ctx.state.focus = None;
                return self.move_to(ctx, &focus.text);
            }
            Event::FurnidataUpdated => (self.kinds, self.counted) = (None, None),
            event if event.ends_room() => self.stop(ctx, self.texts.window.left_room),
            _ => {}
        }
        if self.follow_picker(ctx, event) || self.follow_popup(ctx, event) {
            return;
        }
        let Some(view) = &mut self.view else { return };
        let over =
            |x: f32, y: f32| view.window.accepts(&ctx.state.ui, x as i32, y as i32).then(|| view.in_preview(x as i32, y as i32)).flatten();
        match *event {
            Event::Press { x, y } if over(x, y).is_some() => {
                self.preview.grab([x, y]);
                ctx.state.ui.activate(view.window.id());
            }
            Event::Hover { x, y } if self.preview.is_grabbed() => self.preview.drag([x, y]),
            Event::Wheel { steps, x, y } if over(x, y).is_some() => {
                if let Some(at) = over(x, y) {
                    self.preview.wheel(steps, at, view.preview_size());
                }
            }
            Event::Press { x, y } => {
                self.drag.press(&view.window, &ctx.state.ui, x as i32, y as i32);
            }
            Event::Hover { x, y } => self.drag.hover(&mut view.window, x as i32, y as i32),
            Event::Release { .. } => {
                self.drag.release();
                self.preview.release();
            }
            Event::Wheel { steps, x, y } => {
                if view.window.accepts(&ctx.state.ui, x as i32, y as i32) {
                    panel::wheel(&mut view.window, steps, x as i32, y as i32);
                }
            }
            Event::Click { x, y } => {
                if let Some(path) = panel::clicked(&view.window, &ctx.state.ui, x as i32, y as i32) {
                    self.click(ctx, &path);
                }
            }
            _ => {}
        }
    }

    fn draw(&mut self, ctx: &mut Ctx, frame: &mut Frame) {
        let Some(boot) = ctx.state.boot.clone() else { return };
        if let Some(picker) = &mut self.picker {
            let state = &mut *ctx.state;
            return WindowPainter::new(&boot.content.ui, &mut state.assets, &mut state.text, &mut frame.overlay)
                .window(picker, &mut state.ui);
        }
        if self.view.is_none() {
            return;
        }
        let now = ctx.time();
        self.preview.follow(now, &mut ctx.state.assets, &boot.gamedata);
        let mut pictures = self.icons(ctx, &boot.gamedata);
        if let Some(view) = &self.view {
            pictures.push((PREVIEW.to_owned(), self.preview.quads(view.preview_size())));
        }
        let bitmaps: Vec<(&str, &[Quad])> = pictures.iter().map(|(name, quads)| (name.as_str(), quads.as_slice())).collect();
        let written = self.new_name.trim();
        let replaced = (!written.is_empty()).then(|| self.contents.replaced_by(written, self.chosen.as_deref())).flatten();
        let controls = Controls {
            drop: self.drop(ctx),
            is_in_room: ctx.state.room.is_some(),
            is_naming_folder: self.is_naming_folder,
            pictures: self.preview.waiting(now),
            replaces: replaced.map(|entry| entry.name.as_str()),
            is_busy: self.is_busy(),
            can_build: self.preset.is_some(),
            side: self.side,
            skips_missing: self.kept.settings.skips_missing,
            sets_wired: self.kept.settings.sets_wired,
        };
        let Some(view) = &mut self.view else { return };
        let state = &mut *ctx.state;
        let entry = |index: usize| {
            let entry = self.contents.entries.get(index)?;
            Some((entry, self.chosen.as_deref() == Some(entry.name.as_str())))
        };
        view.show_controls(&controls);
        view.say(&self.line);
        view.refresh(&self.rows, entry, &self.needs, self.journal.lines(), state.ui.mouse);
        for (field, text) in [(SEARCH, &self.search), (NEW_NAME, &self.new_name), (FOLDER_NAME, &self.folder_name)] {
            let editing = state.focus.as_ref().filter(|focus| focus.is(NAME, field));
            show_input(&mut view.window, field, text, Caret::of(editing));
        }
        WindowPainter::new(&boot.content.ui, &mut state.assets, &mut state.text, &mut frame.overlay)
            .with_bitmaps(&bitmaps)
            .window(&mut view.window, &mut state.ui);
        if let Some(popup) = &mut self.popup {
            WindowPainter::new(&boot.content.ui, &mut state.assets, &mut state.text, &mut frame.overlay)
                .window(&mut popup.window, &mut state.ui);
        }
    }
}
