use ui::layout::Node;
use ui::window::Window;

use super::journal::is_trouble;
use super::library::{Entry, Row, split};
use super::settings::{self, Settings};
use super::stock::{Need, Source};
use super::texts::{self, Texts, fill};
use crate::host::State;
use crate::windows::dropdown;
use crate::windows::lazy_list::LazyList;
use crate::windows::lists;

const VIEW: &str = "presets_window";
const PARTS: &str = "presets_parts";
const PRESETS: &str = "presets";
const NEEDS: &str = "needs";
pub const SOURCE_MENU: &str = "source_menu";
pub const FOLDER_MENU: &str = "folder_menu";
const INDENT: i32 = 14;
const LOG: &str = "log_lines";
const LOG_HEIGHT: i32 = 16;
const TIP: &str = "tool_tip_caption";
const PRESET_HEIGHT: i32 = 22;
const NEED_HEIGHT: i32 = 30;
const ICON: &str = "need_icon_";
pub const ICON_SIDE: f32 = 28.0;
pub const PREVIEW: &str = "preview";
const PREVIEW_REGION: &str = "preview_region";
const ROW: &str = "list_row_";
const MISSING: &str = "0xb3261e";
const KILOBYTE: u64 = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Row(usize),
    Search,
    Name,
    FolderName,
    Menu(&'static str),
    Drop,
    DropAnywhere,
    Settings,
    Log,
    Usual,
    SkipMissing,
    SetWired,
    Build,
    Stop,
    Area,
    Room,
}

impl Click {
    pub fn of(path: &[String]) -> Option<Self> {
        path.iter().find_map(|name| {
            Some(match name.as_str() {
                super::SEARCH | "search_box" => Self::Search,
                super::NEW_NAME | "name_box" => Self::Name,
                super::FOLDER_NAME | "folder_box" => Self::FolderName,
                SOURCE_MENU => Self::Menu(SOURCE_MENU),
                FOLDER_MENU => Self::Menu(FOLDER_MENU),
                "drop_button" => Self::Drop,
                "free_button" => Self::DropAnywhere,
                "settings_button" => Self::Settings,
                "log_button" => Self::Log,
                "usual_button" => Self::Usual,
                "wired_checkbox" => Self::SetWired,
                "skip_checkbox" => Self::SkipMissing,
                "build_button" => Self::Build,
                "stop_button" => Self::Stop,
                "area_button" => Self::Area,
                "room_button" => Self::Room,
                name => match settings::MENUS.into_iter().find(|menu| *menu == name) {
                    Some(menu) => Self::Menu(menu),
                    None => Self::Row(name.strip_prefix(ROW)?.parse().ok()?),
                },
            })
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Preview,
    Settings,
    Log,
}

impl Side {
    pub fn toggled(self, other: Self) -> Self {
        if self == other { Self::Preview } else { other }
    }
}

pub struct Controls<'a> {
    pub is_busy: bool,
    pub can_build: bool,
    pub side: Side,
    pub skips_missing: bool,
    pub sets_wired: bool,
    pub drop: Option<(i32, i32)>,
    pub is_in_room: bool,
    pub is_naming_folder: bool,
    pub replaces: Option<&'a str>,
    pub pictures: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChoice {
    Known(String),
    New,
}

pub struct PresetsWindow {
    pub window: Window,
    texts: &'static texts::Window,
    preset: Node,
    folder: Node,
    need: Node,
    log: Node,
    folders: Vec<String>,
    presets: LazyList,
    needs: LazyList,
    log_lines: LazyList,
    logged: usize,
}

fn caption(root: &mut Node, name: &str, text: impl Into<String>) {
    if let Some(node) = root.find_mut(name) {
        node.caption = text.into();
    }
}

fn size(length: u64) -> String {
    format!("{} KB", length.div_ceil(KILOBYTE))
}

fn indent(row: &mut Node, name: &str, depth: usize) {
    if let Some(node) = row.find_mut(name) {
        let by = (INDENT * depth as i32).min(node.rect.w / 2);
        node.rect.x += by;
        node.rect.w -= by;
    }
}

fn folder_row(template: &Node, at: usize, (name, depth): (&str, usize), count: usize, is_open: bool) -> Node {
    let mut row = template.clone();
    row.name = format!("{ROW}{at}").into();
    row.vars.insert(TIP.into(), name.into());
    caption(&mut row, "folder_title", split(name).1);
    caption(&mut row, "folder_count", count.to_string());
    for (arrow, is_shown) in [("arrow_open", is_open), ("arrow_closed", !is_open)] {
        if let Some(node) = row.find_mut(arrow) {
            node.visible = is_shown;
            node.rect.x += INDENT * depth as i32;
        }
    }
    indent(&mut row, "folder_title", depth);
    row
}

fn preset_row(template: &Node, at: usize, entry: &Entry, depth: Option<usize>, is_chosen: bool) -> Node {
    let mut row = template.clone();
    row.name = format!("{ROW}{at}").into();
    caption(&mut row, "row_name", if depth.is_some() { entry.title() } else { entry.name.as_str() });
    row.vars.insert(TIP.into(), entry.name.as_str().into());
    indent(&mut row, "row_name", depth.unwrap_or_default());
    caption(&mut row, "row_size", size(entry.length));
    if let Some(mark) = row.find_mut("row_chosen") {
        mark.visible = is_chosen;
    }
    row
}

fn need_row(template: &Node, at: usize, need: &Need) -> Node {
    let mut row = template.clone();
    if let Some(icon) = row.find_mut("need_icon") {
        icon.name = format!("{ICON}{at}").into();
    }
    row.vars.insert(TIP.into(), format!("{} ({})", need.name, need.class).into());
    caption(&mut row, "need_name", need.name.as_str());
    let count = if need.missing > 0 { format!("{} / {}", need.wanted - need.missing, need.wanted) } else { need.wanted.to_string() };
    caption(&mut row, "need_count", count);
    if need.missing > 0 {
        for name in ["need_name", "need_count"] {
            if let Some(node) = row.find_mut(name) {
                node.vars.insert("text_color".into(), MISSING.into());
            }
        }
    }
    row
}

fn log_row(template: &Node, line: &str) -> Node {
    let mut row = template.clone();
    row.vars.insert(TIP.into(), line.into());
    caption(&mut row, "log_text", line);
    if let Some(node) = row.find_mut("log_text").filter(|_| is_trouble(line)) {
        node.vars.insert("text_color".into(), MISSING.into());
    }
    row
}

fn translate(window: &mut Window, texts: &texts::Window) {
    window.root.caption = texts.title.into();
    for (name, text) in [
        ("search_label", texts.search),
        ("log_button", texts.log),
        ("folder_label", texts.folder),
        ("source_label", texts.source),
        ("free_button", texts.automatic),
        ("build_button", texts.build),
        ("stop_button", texts.stop),
        ("settings_title", texts.settings),
        ("tile_label", texts.tile),
        ("placing_label", texts.placing_pause),
        ("moving_label", texts.moving_pause),
        ("wired_label", texts.wired_pause),
        ("checks_label", texts.checks),
        ("skip_label", texts.builds_anyway),
        ("set_wired_label", texts.sets_wired),
        ("settings_note", texts.pace_note),
        ("usual_button", texts.usual_settings),
        ("area_button", texts.area),
        ("room_button", texts.whole_room),
    ] {
        window.caption(name, text);
    }
    for (name, tip) in [("log_button", texts.log_tip), ("settings_button", texts.settings)] {
        if let Some(node) = window.node_mut(name) {
            node.vars.insert(TIP.into(), tip.into());
        }
    }
}

fn restart(list: &mut LazyList, root: &mut Node, name: &str, height: i32, count: usize) {
    list.set_heights(std::iter::repeat_n(height, count));
    if let Some(items) = lists::items_mut(root, name) {
        items.scroll = 0;
    }
}

impl PresetsWindow {
    pub fn open(state: &mut State, own: &'static Texts) -> Option<Self> {
        let boot = state.boot.clone()?;
        let (ui, texts, own) = (&boot.content.ui, &boot.gamedata.texts, &own.window);
        let parts = state.views.root(PARTS, ui, texts, &mut state.text, &[])?;
        let mut window = state.views.window(VIEW, ui, texts, &mut state.text, &[])?;
        let part = |name: &str| parts.find(name).cloned();
        let (preset, folder, need, log) = (part("preset_row")?, part("folder_row")?, part("need_row")?, part("log_row")?);
        dropdown::populate(&mut window, SOURCE_MENU, Source::ALL.map(|source| source.name(own).to_owned()).to_vec(), 0);
        for menu in settings::MENUS {
            dropdown::populate(&mut window, menu, settings::options(menu, own), 0);
        }
        translate(&mut window, own);
        window.arrange();
        window.center(state.screen.size());
        state.ui.activate(window.id());
        let lists = [(); 3].map(|()| LazyList::default());
        let [presets, needs, log_lines] = lists;
        Some(Self { window, texts: own, preset, folder, need, log, folders: Vec::new(), presets, needs, log_lines, logged: 0 })
    }

    pub fn show_presets(&mut self, count: usize, from_the_top: bool) {
        if from_the_top {
            restart(&mut self.presets, &mut self.window.root, PRESETS, PRESET_HEIGHT, count);
        } else {
            self.presets.set_heights(std::iter::repeat_n(PRESET_HEIGHT, count));
        }
    }

    pub fn show_settings(&mut self, settings: &Settings) {
        let source = Source::ALL.iter().position(|one| *one == settings.source).unwrap_or_default();
        for (menu, option) in settings::MENUS.map(|menu| (menu, settings.option(menu))).into_iter().chain([(SOURCE_MENU, source)]) {
            if let Some(menu) = self.window.node_mut(menu) {
                ui::dropmenu::select(menu, option);
            }
        }
    }

    pub fn show_folders(&mut self, folders: &[String], chosen: Option<&str>) {
        self.folders = [String::new()].into_iter().chain(folders.iter().cloned()).collect();
        let at = chosen.map(|name| split(name).0).and_then(|folder| self.folders.iter().position(|known| known == folder));
        let shown = self.folders.iter().map(|folder| if folder.is_empty() { self.texts.no_folder.to_owned() } else { folder.clone() });
        let items = shown.chain([self.texts.new_folder.to_owned()]).collect();
        dropdown::populate(&mut self.window, FOLDER_MENU, items, at.map_or(-1, |at| at as i32));
    }

    pub fn folder_choice(&self, option: usize) -> FolderChoice {
        self.folders.get(option).map_or(FolderChoice::New, |folder| FolderChoice::Known(folder.clone()))
    }

    pub fn show_needs(&mut self, count: usize) {
        restart(&mut self.needs, &mut self.window.root, NEEDS, NEED_HEIGHT, count);
    }

    pub fn mark_chosen(&mut self) {
        self.presets.invalidate();
    }

    pub fn describe(&mut self, name: &str, facts: &str) {
        self.window.caption("preset_name", split(name).1);
        if let Some(title) = self.window.node_mut("name_region") {
            title.vars.insert(TIP.into(), name.into());
        }
        self.window.caption("preset_facts", facts);
    }

    pub fn show_controls(&mut self, controls: &Controls) {
        let texts = self.texts;
        let drop = match controls.drop {
            Some((x, y)) => fill(texts.drop_at, &[("x", &x), ("y", &y)]),
            None => texts.choose_drop.into(),
        };
        self.window.caption("drop_button", drop);
        let note = controls.pictures.map(|(ready, all)| fill(texts.pictures, &[("ready", &ready), ("all", &all)]));
        self.window.caption("preview_note", note.unwrap_or_default());
        self.window.enable("drop_button", controls.is_in_room && !controls.is_busy);
        self.window.enable("free_button", controls.drop.is_some() && !controls.is_busy);
        self.window.show(FOLDER_MENU, controls.can_build && !controls.is_naming_folder);
        self.window.show("folder_label", controls.can_build);
        self.window.show("folder_box", controls.can_build && controls.is_naming_folder);
        let new = controls.replaces.map_or_else(|| texts.new_preset.into(), |name| fill(texts.replaces, &[("name", &split(name).1)]));
        self.window.caption("new_label", new);
        for (part, side) in [("settings_box", Side::Settings), ("log_box", Side::Log), ("preview_box", Side::Preview)] {
            self.window.show(part, controls.side == side);
        }
        self.window.select("skip_checkbox", controls.skips_missing);
        self.window.select("wired_checkbox", controls.sets_wired);
        self.window.enable("build_button", controls.can_build && !controls.is_busy);
        self.window.enable("stop_button", controls.is_busy);
        for name in ["area_button", "room_button"] {
            self.window.enable(name, !controls.is_busy);
        }
    }

    pub fn needs_in_sight(&self) -> std::ops::Range<usize> {
        let Some(list) = lists::items(&self.window.root, NEEDS) else { return 0..0 };
        let row = |height: i32| usize::try_from(height / NEED_HEIGHT).unwrap_or_default();
        row(list.scroll)..row(list.scroll + list.rect.h) + 1
    }

    pub fn icon_name(at: usize) -> String {
        format!("{ICON}{at}")
    }

    pub fn preview_size(&self) -> [f32; 2] {
        self.window.rect_of(PREVIEW).map_or([0.0; 2], |rect| [rect.w as f32, rect.h as f32])
    }

    pub fn in_preview(&self, x: i32, y: i32) -> Option<[f32; 2]> {
        let is_there = self.window.hit(x, y)?.iter().any(|name| name == PREVIEW_REGION);
        let rect = self.window.rect_of(PREVIEW)?;
        is_there.then(|| [(x - rect.x) as f32, (y - rect.y) as f32])
    }

    fn follow_log(&mut self, lines: &[String]) -> bool {
        let Some(list) = lists::items_mut(&mut self.window.root, LOG) else { return false };
        if self.logged != lines.len() {
            let is_at_the_end = list.scroll + list.rect.h + LOG_HEIGHT >= self.log_lines.height();
            self.log_lines.set_heights(std::iter::repeat_n(LOG_HEIGHT, lines.len()));
            self.logged = lines.len();
            if is_at_the_end {
                list.scroll = self.log_lines.height();
            }
        }
        let log = &self.log;
        self.log_lines.refresh(list, |index, _| lines.get(index).map_or_else(Node::default, |line| log_row(log, line)))
    }

    pub fn say(&mut self, line: &str) {
        self.window.caption("presets_status", line);
    }

    pub fn refresh<'a>(
        &mut self,
        rows: &[Row],
        entry: impl Fn(usize) -> Option<(&'a Entry, bool)>,
        needs: &[Need],
        log: &[String],
        mouse: (i32, i32),
    ) {
        let has_log = self.follow_log(log);
        let (preset, folder, need) = (&self.preset, &self.folder, &self.need);
        let has_presets = lists::items_mut(&mut self.window.root, PRESETS).is_some_and(|list| {
            self.presets.refresh(list, |at, _| match rows.get(at) {
                Some(Row::Folder { name, depth, count, is_open }) => folder_row(folder, at, (name, *depth), *count, *is_open),
                Some(Row::Preset { index, depth }) => {
                    entry(*index).map_or_else(Node::default, |(entry, is_chosen)| preset_row(preset, at, entry, Some(*depth), is_chosen))
                }
                Some(Row::Found(index)) => {
                    entry(*index).map_or_else(Node::default, |(entry, is_chosen)| preset_row(preset, at, entry, None, is_chosen))
                }
                None => Node::default(),
            })
        });
        let has_needs = lists::items_mut(&mut self.window.root, NEEDS).is_some_and(|list| {
            self.needs.refresh(list, |index, _| needs.get(index).map_or_else(Node::default, |one| need_row(need, index, one)))
        });
        if has_presets || has_needs || has_log {
            self.window.arrange();
            self.window.hover(mouse.0, mouse.1, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_knows_its_button_or_its_preset() {
        let path = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        assert_eq!(Click::of(&path(&["presets_window", "presets", "list_row_12"])), Some(Click::Row(12)));
        assert_eq!(Click::of(&path(&["presets_window", "build_button"])), Some(Click::Build));
        assert_eq!(Click::of(&path(&["presets_window", "name_box", "new_name"])), Some(Click::Name));
        assert_eq!(Click::of(&path(&["presets_window"])), None);
    }

    #[test]
    fn a_size_is_never_zero_for_a_file_with_something() {
        assert_eq!([0, 1, 1_024, 1_025].map(size), ["0 KB", "1 KB", "1 KB", "2 KB"]);
    }
}
