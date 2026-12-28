mod effort;
mod icons;
mod menu;
mod pictures;
mod stand;
mod views;

pub use self::effort::{BuiltIn, Effort};
pub use self::icons::{ToolbarAddition, ToolbarAdditions};
pub use self::menu::{FriendMenu, MenuAdditions, MenuOwner, menu_label};
pub use self::pictures::{PLUGINS_BUTTON_ICON, PLUGINS_ICON, PRESETS_ICON, adopt_pictures};
pub use self::stand::{ShownProfile, Stand, StandRoom};
pub use self::views::{AddedTab, AddedTabs, Bitmap, touched};

pub const PLUGINS_LINK: &str = "plugins/open";
pub const CATALOGUE_LINK: &str = "plugins/catalogue";
pub const PRESETS: &str = "presets";
pub const PRESETS_LINK: &str = "presets/open";
pub const PRESETS_ADDITION: u32 = u32::MAX;

#[derive(Default)]
pub struct Additions {
    pub toolbar: ToolbarAdditions,
    pub menu: MenuAdditions,
    pub friend_menu: MenuAdditions,
    pub settings: AddedTabs,
    pub stand: StandRoom,
    pub profile: Option<ShownProfile>,
    pub bar: ui::window::Look,
    pub is_for_developers: bool,
    pub is_without_presets: bool,
    pub presets_effort: Effort,
    pub presets_elsewhere: std::time::Duration,
    pub plugins_title: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AdditionUse {
    Icon(u32),
    MenuChanged(MenuOwner),
    MenuEntry(usize),
    FriendMenuAsked(FriendMenu),
    FriendEntry(usize),
    TabTurned,
    Pressed { name: String, at: ui::skin::Rect, x: i32 },
    Clicked { name: String, at: ui::skin::Rect },
}
