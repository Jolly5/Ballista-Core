use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct BridgeConfigRow {
    pub index: usize,
    #[serde(rename = "type")]
    pub row_type: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_true")]
    pub sensitive: bool,
    #[serde(default = "default_true")]
    pub editable: bool,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub selected: usize,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub value: f64,
    #[serde(default)]
    pub min: f64,
    #[serde(default)]
    pub max: f64,
    #[serde(default)]
    pub step: f64,
    #[serde(default)]
    pub digits: u32,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub button_icon: String,
    #[serde(default)]
    pub button_label: String,
    #[serde(default)]
    pub suggested: bool,
    #[serde(default)]
    pub expanded: bool,
    #[serde(default)]
    pub depth: u32,
    #[serde(default)]
    pub inline: bool,
}
