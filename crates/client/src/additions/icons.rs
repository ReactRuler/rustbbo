#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarAddition {
    pub id: u32,
    pub image: String,
    pub tip: String,
    pub count: u32,
    pub is_active: bool,
}

#[derive(Debug, Default)]
pub struct ToolbarAdditions {
    icons: Vec<ToolbarAddition>,
    presets: Option<ToolbarAddition>,
    revision: u32,
}

impl ToolbarAdditions {
    pub fn set(&mut self, icons: Vec<ToolbarAddition>) {
        if self.icons != icons {
            self.icons = icons;
            self.revision += 1;
        }
    }

    pub fn set_presets(&mut self, icon: Option<ToolbarAddition>) {
        if self.presets != icon {
            self.presets = icon;
            self.revision += 1;
        }
    }

    pub fn shown(&self) -> Vec<ToolbarAddition> {
        self.presets.iter().chain(&self.icons).cloned().collect()
    }

    pub fn icons(&self) -> &[ToolbarAddition] {
        &self.icons
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }
}
