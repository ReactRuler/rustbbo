mod dutch;
mod english;
mod finnish;
mod french;
mod german;
mod italian;
mod portuguese;
mod spanish;
mod turkish;

use std::fmt::Display;

use crate::modules::game_chat::translate::engine::Language;

#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    pub title: &'static str,
    pub search: &'static str,
    pub log: &'static str,
    pub log_tip: &'static str,
    pub settings: &'static str,
    pub folder: &'static str,
    pub no_folder: &'static str,
    pub new_folder: &'static str,
    pub source: &'static str,
    pub inventory_first: &'static str,
    pub club_first: &'static str,
    pub only_inventory: &'static str,
    pub only_club: &'static str,
    pub choose_drop: &'static str,
    pub drop_at: &'static str,
    pub automatic: &'static str,
    pub build: &'static str,
    pub stop: &'static str,
    pub tile: &'static str,
    pub placing_pause: &'static str,
    pub moving_pause: &'static str,
    pub wired_pause: &'static str,
    pub checks: &'static str,
    pub builds_anyway: &'static str,
    pub sets_wired: &'static str,
    pub pace_note: &'static str,
    pub usual_settings: &'static str,
    pub usual: &'static str,
    pub never: &'static str,
    pub once: &'static str,
    pub twice: &'static str,
    pub times: &'static str,
    pub new_preset: &'static str,
    pub replaces: &'static str,
    pub area: &'static str,
    pub whole_room: &'static str,
    pub pictures: &'static str,
    pub facts: &'static str,
    pub choose_preset: &'static str,
    pub reading_preset: &'static str,
    pub reading_folder: &'static str,
    pub in_folder: &'static str,
    pub pick_root: &'static str,
    pub outside_here: &'static str,
    pub pick_drop: &'static str,
    pub bad_name: &'static str,
    pub exists: &'static str,
    pub no_access: &'static str,
    pub not_saved: &'static str,
    pub not_read: &'static str,
    pub too_far: &'static str,
    pub saved: &'static str,
    pub moved: &'static str,
    pub moved_out: &'static str,
    pub folder_help: &'static str,
    pub busy: &'static str,
    pub no_room: &'static str,
    pub test_mode: &'static str,
    pub area_taken: &'static str,
    pub no_preset: &'static str,
    pub no_rights: &'static str,
    pub loading_inventory: &'static str,
    pub missing_red: &'static str,
    pub drop_set: &'static str,
    pub drop_unset: &'static str,
    pub name_first: &'static str,
    pub drag_area: &'static str,
    pub nothing_chosen: &'static str,
    pub stopped: &'static str,
    pub left_room: &'static str,
    pub stays: &'static str,
    pub saved_without_wired: &'static str,
    pub saving: &'static str,
    pub turned_off: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Jobs {
    pub no_furni: &'static str,
    pub reading_variables: &'static str,
    pub reading_wired: &'static str,
    pub variables_unsent: &'static str,
    pub wired_hidden: &'static str,
    pub no_such_tile: &'static str,
    pub no_tile: &'static str,
    pub no_floor: &'static str,
    pub does_not_fit: &'static str,
    pub bad_drop: &'static str,
    pub no_level_floor: &'static str,
    pub none_left: &'static str,
    pub stopped_full: &'static str,
    pub stopped_refused: &'static str,
    pub not_placed: &'static str,
    pub placing: &'static str,
    pub backgrounds: &'static str,
    pub setting_up: &'static str,
    pub moving: &'static str,
    pub checking: &'static str,
    pub built: &'static str,
    pub built_wired: &'static str,
    pub built_misplaced: &'static str,
    pub built_full: &'static str,
    pub built_refused: &'static str,
    pub cannot_wire: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Log {
    pub begins: &'static str,
    pub missing: &'static str,
    pub room: &'static str,
    pub area: &'static str,
    pub outside: &'static str,
    pub tile: &'static str,
    pub drop_chosen: &'static str,
    pub drop_found: &'static str,
    pub settings: &'static str,
    pub placing: &'static str,
    pub drops_owned: &'static str,
    pub drops_lent: &'static str,
    pub arrived: &'static str,
    pub refusal: &'static str,
    pub notice: &'static str,
    pub none_left: &'static str,
    pub placed: &'static str,
    pub full: &'static str,
    pub keeps_refusing: &'static str,
    pub lost: &'static str,
    pub background: &'static str,
    pub place: &'static str,
    pub moves: &'static str,
    pub misplaced: &'static str,
    pub moving: &'static str,
    pub check: &'static str,
    pub variables: &'static str,
    pub no_variables: &'static str,
    pub settings_refused: &'static str,
    pub no_answer: &'static str,
    pub no_wired: &'static str,
    pub setting_up: &'static str,
    pub wired: &'static str,
    pub posed: &'static str,
    pub saved: &'static str,
    pub silent: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Texts {
    pub window: Window,
    pub jobs: Jobs,
    pub log: Log,
}

impl Default for &'static Texts {
    fn default() -> Self {
        &english::TEXTS
    }
}

pub fn for_language(language: Language) -> &'static Texts {
    match language {
        Language::Spanish => &spanish::TEXTS,
        Language::German => &german::TEXTS,
        Language::French => &french::TEXTS,
        Language::Italian => &italian::TEXTS,
        Language::Portuguese => &portuguese::TEXTS,
        Language::Dutch => &dutch::TEXTS,
        Language::Finnish => &finnish::TEXTS,
        Language::Turkish => &turkish::TEXTS,
        Language::English | Language::Polish | Language::Russian | Language::Swedish => &english::TEXTS,
    }
}

pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    values.iter().fold(text.to_owned(), |text, (key, value)| text.replace(&format!("%{key}%"), &value.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANGUAGES: [Language; 9] = [
        Language::English,
        Language::Spanish,
        Language::German,
        Language::French,
        Language::Italian,
        Language::Portuguese,
        Language::Dutch,
        Language::Finnish,
        Language::Turkish,
    ];

    fn lines(language: Language) -> Vec<String> {
        format!("{:#?}", for_language(language)).lines().map(str::to_owned).collect()
    }

    fn keys(line: &str) -> Vec<&str> {
        let mut keys: Vec<_> = line.split('%').skip(1).step_by(2).collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn every_language_says_the_same_things_with_the_same_values() {
        let english = lines(Language::English);
        for language in LANGUAGES {
            let own = lines(language);
            assert_eq!(own.len(), english.len(), "{language:?}");
            for (own, english) in own.iter().zip(&english) {
                assert_eq!(keys(own), keys(english), "{language:?}: {own}");
                assert!(!own.contains(": \"\""), "{language:?}: {own}");
            }
            let same = own.iter().zip(&english).filter(|(own, english)| own.contains(' ') && own.contains("\"") && own == english).count();
            assert!(language == Language::English || same < 12, "{language:?}: {same} texts are the English ones");
        }
    }

    #[test]
    fn it_only_uses_marks_that_the_font_draws() {
        for language in LANGUAGES {
            assert!(!format!("{:?}", for_language(language)).contains(['«', '»', '„', '“', '”', '’', '…']), "{language:?}");
        }
    }

    #[test]
    fn the_values_take_the_place_of_their_keys() {
        assert_eq!(fill("%x%, %y% and %x%", &[("x", &4), ("y", &"b")]), "4, b and 4");
    }
}
