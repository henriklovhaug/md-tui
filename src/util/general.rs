use std::sync::LazyLock;

use config::{Config, Environment, File};
use serde::Deserialize;

#[derive(Debug)]
pub struct GeneralConfig {
    pub width: u16,
    pub gitignore: bool,
    pub scan_depth: usize,
    pub centering: Centering,
    pub help_menu: bool,
    pub document_header: bool,
    pub file_tree_directory_header: bool,
    pub document_header_full_path: bool,
    pub heading_style: HeadingStyle,
    pub big_headings: bool,
    pub file_tree_details: bool,
    pub scrollbar: bool,
    pub image_max_height: u16,
    pub remember_position: bool,
    pub position_cache_ttl_minutes: u64,
    pub escape_quits: bool,
}

impl GeneralConfig {
    /// Rows left for the document on a screen `height` rows tall, under its header line, if a
    /// named document shows one, and above the help bar.
    #[must_use]
    pub fn document_height(&self, height: u16, named: bool) -> u16 {
        let header = u16::from(self.document_header && named);
        height.saturating_sub(header + if self.help_menu { 5 } else { 0 })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Centering {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadingStyle {
    Hashes,
    Bars,
}

pub static GENERAL_CONFIG: LazyLock<GeneralConfig> = LazyLock::new(|| general_config(&settings()));

/// The user's settings: `~/.config/mdt/config.toml`, overridden by the environment.
#[must_use]
pub fn settings() -> Config {
    // Fall back to no config file instead of panicking when home is unavailable.
    let config_dir = dirs::home_dir().unwrap_or_default();
    let config_file = config_dir.join(".config").join("mdt").join("config.toml");
    let mut builder = Config::builder();
    if let Some(path) = config_file.to_str() {
        builder = builder.add_source(File::with_name(path).required(false));
    }
    builder
        .add_source(environment())
        .build()
        .unwrap_or_default()
}

/// `MDT_<KEY>` overrides `<key>` from the config file for one launch. The keys are flat, so
/// there is no nesting separator: `MDT_HELP_MENU` reads as `help_menu`, not `help.menu`.
fn environment() -> Environment {
    Environment::with_prefix("MDT")
}

fn general_config(settings: &Config) -> GeneralConfig {
    let width = settings.get::<u16>("width").unwrap_or(100);
    GeneralConfig {
        // width = 0 means "use full terminal width"
        width: if width == 0 { u16::MAX } else { width },
        gitignore: settings.get::<bool>("gitignore").unwrap_or(false),
        scan_depth: settings.get::<usize>("scan_depth").unwrap_or(5),
        centering: settings
            .get::<Centering>("alignment")
            .unwrap_or(Centering::Left),
        help_menu: settings.get::<bool>("help_menu").unwrap_or(true),
        document_header: shows_document_header(settings),
        file_tree_directory_header: settings
            .get::<bool>("file_tree_directory_header")
            .unwrap_or(false),
        document_header_full_path: settings
            .get::<bool>("document_header_full_path")
            .unwrap_or(false),
        heading_style: settings
            .get::<HeadingStyle>("heading_style")
            .unwrap_or(HeadingStyle::Hashes),
        big_headings: settings.get::<bool>("big_headings").unwrap_or(false),
        file_tree_details: settings.get::<bool>("file_tree_details").unwrap_or(false),
        scrollbar: settings.get::<bool>("scrollbar").unwrap_or(true),
        image_max_height: settings.get::<u16>("image_max_height").unwrap_or(20).max(1),
        remember_position: settings.get::<bool>("remember_position").unwrap_or(true),
        position_cache_ttl_minutes: settings
            .get::<u64>("position_cache_ttl_minutes")
            .unwrap_or(60),
        escape_quits: settings.get::<bool>("escape_quits").unwrap_or(false),
    }
}

/// The full path option is the more specific of the two, so it shows the header by itself.
fn shows_document_header(settings: &Config) -> bool {
    settings.get::<bool>("document_header").unwrap_or(false)
        || settings
            .get::<bool>("document_header_full_path")
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shows_header_with(document_header: bool, full_path: bool) -> bool {
        let settings = Config::builder()
            .set_override("document_header", document_header)
            .and_then(|builder| builder.set_override("document_header_full_path", full_path))
            .and_then(|builder| builder.build())
            .unwrap();
        shows_document_header(&settings)
    }

    fn config_from_env(name: &str, value: &str) -> GeneralConfig {
        let vars = [(name.to_string(), value.to_string())]
            .into_iter()
            .collect();
        let settings = Config::builder()
            .add_source(environment().source(Some(vars)))
            .build()
            .unwrap();
        general_config(&settings)
    }

    #[test]
    fn help_menu_env_var_hides_the_help_hint() {
        assert!(!config_from_env("MDT_HELP_MENU", "false").help_menu);
    }

    #[test]
    fn escape_quits_env_var_turns_it_on() {
        assert!(config_from_env("MDT_ESCAPE_QUITS", "true").escape_quits);
    }

    #[test]
    fn big_headings_is_off_by_default() {
        assert!(!general_config(&Config::default()).big_headings);
    }

    #[test]
    fn big_headings_env_var_turns_it_on() {
        assert!(config_from_env("MDT_BIG_HEADINGS", "true").big_headings);
    }

    #[test]
    fn document_header_is_off_by_default() {
        assert!(!shows_document_header(&Config::default()));
    }

    #[test]
    fn scan_depth_defaults_to_five() {
        assert_eq!(general_config(&Config::default()).scan_depth, 5);
    }

    #[test]
    fn scan_depth_env_var_overrides_the_default() {
        assert_eq!(config_from_env("MDT_SCAN_DEPTH", "3").scan_depth, 3);
    }

    #[test]
    fn either_option_shows_the_document_header() {
        assert!(!shows_header_with(false, false));
        assert!(shows_header_with(true, false));
        assert!(shows_header_with(false, true));
        assert!(shows_header_with(true, true));
    }
}
