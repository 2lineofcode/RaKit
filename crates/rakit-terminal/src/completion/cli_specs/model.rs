use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Arg {
    pub(super) name: String,
    pub(super) templates: Vec<String>,
    pub(super) suggestions: Vec<Suggestion>,
    pub(super) optional: bool,
    pub(super) variadic: bool,
    pub(super) command: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Suggestion {
    pub(super) names: Vec<String>,
    pub(super) description: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct OptionSpec {
    pub(super) names: Vec<String>,
    pub(super) description: String,
    pub(super) args: Vec<Arg>,
    pub(super) repeatable: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Spec {
    pub(super) names: Vec<String>,
    pub(super) description: String,
    pub(super) args: Vec<Arg>,
    pub(super) options: Vec<OptionSpec>,
    pub(super) subcommands: Vec<Spec>,
}
