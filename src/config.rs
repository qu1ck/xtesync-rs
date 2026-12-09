use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One OPDS server, listed in the books-pane server dropdown in config order.
/// Password is stored in the config file (mode 0600).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ServerConfig {
    /// Name shown in the dropdown; `base_url` is the label when this is blank.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl ServerConfig {
    /// The dropdown label: name, else base_url, else "server".
    pub fn label(&self) -> String {
        if !self.name.is_empty() {
            self.name.clone()
        } else if !self.base_url.is_empty() {
            self.base_url.clone()
        } else {
            "server".to_string()
        }
    }
}

/// The single-server config format: a `[opds]` section, migrated to `[[servers]]` by
/// `Config::load` so an existing file keeps working.
#[derive(Deserialize)]
struct LegacyOpds {
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
}

/// Device access. `manual_host` is the fallback when UDP broadcast discovery fails. It
/// reaches the device web server, which always answers on port 80; an explicit
/// `host:port` in `manual_host` overrides that port.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeviceConfig {
    #[serde(default)]
    pub manual_host: String,
    #[serde(default = "default_upload_dir")]
    pub upload_dir: String,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            manual_host: String::new(),
            upload_dir: default_upload_dir(),
        }
    }
}

fn default_upload_dir() -> String {
    "/Books".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PathsConfig {
    #[serde(default = "default_staging_dir")]
    pub staging_dir: String,
}

impl Default for PathsConfig {
    fn default() -> Self {
        Self {
            staging_dir: default_staging_dir(),
        }
    }
}

fn default_staging_dir() -> String {
    "$HOME/.cache/xtesync".to_string()
}

/// EPUB conversion pipeline: device preset ("x4" = 480x800, "x3" = 528x792), the image
/// dithering choice, and a toggle for every pipeline step. Every toggle defaults to on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OptimizeConfig {
    #[serde(default = "default_device")]
    pub device: String,
    #[serde(default = "default_true")]
    pub images: bool,
    #[serde(default = "default_true")]
    pub grayscale: bool,
    #[serde(default = "default_true")]
    pub dither: bool,
    #[serde(default = "default_true")]
    pub quantize: bool,
    #[serde(default = "default_true")]
    pub contrast: bool,
    #[serde(default = "default_true")]
    pub light_novel: bool,
    #[serde(default = "default_true")]
    pub strip_attrs: bool,
    #[serde(default = "default_true")]
    pub unused_css: bool,
    #[serde(default = "default_true")]
    pub fonts: bool,
    #[serde(default = "default_true")]
    pub whitespace: bool,
    #[serde(default = "default_true")]
    pub text_cleanup: bool,
    #[serde(default = "default_true")]
    pub normalize_quotes: bool,
    #[serde(default = "default_true")]
    pub generate_cover: bool,
    #[serde(default = "default_true")]
    pub svg_cover: bool,
    #[serde(default = "default_true")]
    pub clean_metadata: bool,
    #[serde(default = "default_true")]
    pub fix_toc: bool,
}

fn default_device() -> String {
    "x4".to_string()
}

fn default_true() -> bool {
    true
}

impl Default for OptimizeConfig {
    fn default() -> Self {
        Self {
            device: default_device(),
            images: true,
            grayscale: true,
            dither: true,
            quantize: true,
            contrast: true,
            light_novel: true,
            strip_attrs: true,
            unused_css: true,
            fonts: true,
            whitespace: true,
            text_cleanup: true,
            normalize_quotes: true,
            generate_cover: true,
            svg_cover: true,
            clean_metadata: true,
            fix_toc: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GuiConfig {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_cover_size")]
    pub cover_size: u32,
    /// Right (device) panel width in pixels, saved on exit.
    #[serde(default = "default_device_width")]
    pub device_width: f32,
    /// Staging panel width in pixels, saved on exit.
    #[serde(default = "default_staging_width")]
    pub staging_width: f32,
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_cover_size() -> u32 {
    crate::covers::DEFAULT_COVER_SIZE
}

fn default_device_width() -> f32 {
    crate::app::DEFAULT_DEVICE_WIDTH
}

fn default_staging_width() -> f32 {
    crate::app::DEFAULT_STAGING_WIDTH
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            cover_size: default_cover_size(),
            device_width: default_device_width(),
            staging_width: default_staging_width(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Config {
    /// Configured OPDS servers, in dropdown order; the first is loaded at startup.
    #[serde(default)]
    pub servers: Vec<ServerConfig>,
    #[serde(default)]
    pub device: DeviceConfig,
    #[serde(default)]
    pub paths: PathsConfig,
    #[serde(default)]
    pub gui: GuiConfig,
    #[serde(default)]
    pub optimize: OptimizeConfig,
}

impl Config {
    /// Config file location: `$XTESYNC_CONFIG` if set, else `~/.config/xtesync/config.toml`.
    pub fn file_path() -> Result<PathBuf> {
        if let Ok(p) = std::env::var("XTESYNC_CONFIG") {
            return Ok(PathBuf::from(p));
        }
        let home = std::env::var("HOME").context("$HOME is not set")?;
        Ok(PathBuf::from(home).join(".config/xtesync/config.toml"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::file_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let mut doc: toml::Table =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        // A file from the single-server build carries `[opds]`; it seeds the first
        // server when `[[servers]]` is absent. A file with both: servers wins.
        let legacy = doc
            .remove("opds")
            .map(|v| v.try_into::<LegacyOpds>().map_err(anyhow::Error::msg))
            .transpose()?;
        let mut cfg: Config = toml::Value::Table(doc)
            .try_into()
            .map_err(anyhow::Error::msg)?;
        if cfg.servers.is_empty()
            && let Some(opds) = legacy
            && !opds.base_url.is_empty()
        {
            cfg.servers.push(ServerConfig {
                name: "Server".to_string(),
                base_url: opds.base_url,
                username: opds.username,
                password: opds.password,
            });
        }
        Ok(cfg)
    }

    /// Loads the config; when the file is missing, writes defaults so the user has a real
    /// file to edit (the app also writes it on Settings Save).
    pub fn load_or_create() -> Result<Self> {
        let path = Self::file_path()?;
        if path.exists() {
            return Self::load();
        }
        let cfg = Self::default();
        cfg.save()?;
        Ok(cfg)
    }

    /// Writes the config file with mode 0600 (secrets live in plain text).
    pub fn save(&self) -> Result<()> {
        let path = Self::file_path()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let body = toml::to_string_pretty(self).context("serializing config")?;
        std::fs::write(&path, body).with_context(|| format!("writing {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("chmod {}", path.display()))?;
        }
        Ok(())
    }

    /// Staging directory for downloaded books, with `$HOME` expanded.
    pub fn staging_dir(&self) -> PathBuf {
        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
        expand_home(&self.paths.staging_dir, &home)
    }

    pub fn dark_theme(&self) -> bool {
        self.gui.theme != "light"
    }

    /// Book cover thumbnail height in pixels, clamped to `MIN_COVER_SIZE..=MAX_COVER_SIZE`.
    pub fn cover_size(&self) -> u32 {
        self.gui
            .cover_size
            .clamp(crate::covers::MIN_COVER_SIZE, crate::covers::MAX_COVER_SIZE)
    }
}

fn expand_home(path: &str, home: &Path) -> PathBuf {
    if let Some(rest) = path.strip_prefix("$HOME/") {
        return home.join(rest);
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit tests that set `$XTESYNC_CONFIG` share this lock; mirrors the `CFG_ENV`
    /// mutex in `tests/integration/render/common.rs`.
    static CFG_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn defaults_round_trip_through_toml() {
        let cfg = Config::default();
        let body = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&body).unwrap();
        assert_eq!(cfg, back);
        assert!(cfg.servers.is_empty(), "no servers by default");
        assert_eq!(cfg.device.upload_dir, "/Books");
        assert_eq!(cfg.optimize.device, "x4");
        assert!(cfg.optimize.dither, "dithering defaults to on");
        assert!(
            cfg.optimize.images && cfg.optimize.fix_toc,
            "every toggle defaults on"
        );
        assert!(
            body.contains("[optimize]") && body.contains("device = \"x4\""),
            "{body}"
        );
    }

    #[test]
    fn optimize_section_fills_defaults() {
        let cfg: Config = toml::from_str("[optimize]\ndither = false\n").unwrap();
        assert_eq!(cfg.optimize.device, "x4");
        assert!(!cfg.optimize.dither);
        assert!(
            cfg.optimize.images,
            "a partial section keeps the other defaults"
        );
    }

    #[test]
    fn partial_file_fills_missing_keys_with_defaults() {
        let cfg: Config =
            toml::from_str("[[servers]]\nname = \"A\"\nbase_url = \"http://x/opds\"\n").unwrap();
        assert_eq!(cfg.servers[0].name, "A");
        assert_eq!(cfg.servers[0].base_url, "http://x/opds");
        assert_eq!(cfg.servers[0].username, "");
        assert_eq!(cfg.device.upload_dir, "/Books");

        // The server label: name wins, base_url is the fallback, "server" the last.
        let mut s = ServerConfig::default();
        assert_eq!(s.label(), "server");
        s.base_url = "http://b/opds".to_string();
        assert_eq!(s.label(), "http://b/opds");
        s.name = "B".to_string();
        assert_eq!(s.label(), "B");
    }

    #[test]
    fn a_legacy_opds_file_seeds_the_first_server() {
        let _guard = CFG_ENV.lock().expect("CFG_ENV lock");
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let path = tmp.path().join("config.toml");
        std::fs::write(
            &path,
            "[opds]\nbase_url = \"http://x/opds\"\nusername = \"u\"\npassword = \"p\"\n",
        )
        .expect("write");
        unsafe { std::env::set_var("XTESYNC_CONFIG", &path) };
        let cfg = Config::load().expect("load");
        assert_eq!(cfg.servers.len(), 1, "the legacy [opds] seeds one server");
        assert_eq!(cfg.servers[0].name, "Server");
        assert_eq!(cfg.servers[0].base_url, "http://x/opds");
        assert_eq!(cfg.servers[0].username, "u");
        assert_eq!(cfg.servers[0].password, "p");
    }

    #[test]
    fn cover_size_defaults_to_250_and_clamps_to_range() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg.gui.cover_size, 250, "the default height is 250px");
        assert_eq!(cfg.cover_size(), 250);
        let cfg: Config = toml::from_str("[gui]\ncover_size = 4000\n").unwrap();
        assert_eq!(cfg.cover_size(), 1000, "4000 clamps to the maximum");
        let cfg: Config = toml::from_str("[gui]\ncover_size = 5\n").unwrap();
        assert_eq!(cfg.cover_size(), 30, "5 clamps to the minimum");
        let cfg: Config = toml::from_str("[gui]\ncover_size = 180\n").unwrap();
        assert_eq!(cfg.cover_size(), 180, "in-range values pass through");
    }

    #[test]
    fn panel_widths_default_and_round_trip() {
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(
            (cfg.gui.staging_width, cfg.gui.device_width),
            (265.0, 300.0),
            "the panes start at the default widths"
        );
        let cfg: Config =
            toml::from_str("[gui]\nstaging_width = 280.0\ndevice_width = 360.0\n").unwrap();
        let body = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&body).unwrap();
        assert_eq!(
            (back.gui.staging_width, back.gui.device_width),
            (280.0, 360.0),
            "the widths survive the config file"
        );
        let cfg: Config = toml::from_str("[gui]\ncover_size = 300\n").unwrap();
        assert_eq!(
            (cfg.gui.staging_width, cfg.gui.device_width),
            (265.0, 300.0),
            "a gui section without the widths fills them from the defaults"
        );
        // A config file written by an older build still carries gui.nav_width; serde
        // ignores the key, so the panes fall back to their defaults.
        let cfg: Config = toml::from_str("[gui]\nnav_width = 320.0\n").unwrap();
        assert_eq!(
            (cfg.gui.staging_width, cfg.gui.device_width),
            (265.0, 300.0),
            "the removed nav_width key does not break an existing config file"
        );
    }

    #[test]
    fn staging_dir_expands_home() {
        let home = PathBuf::from("/tmp/xtesync-home");
        assert_eq!(
            expand_home("$HOME/.cache/xtesync", &home),
            PathBuf::from("/tmp/xtesync-home/.cache/xtesync")
        );
        assert_eq!(
            expand_home("/srv/staging", &home),
            PathBuf::from("/srv/staging")
        );
    }

    #[test]
    fn missing_config_file_is_created_with_defaults() {
        // `$XTESYNC_CONFIG` is process-global; `CFG_ENV` serialises the env tests.
        let _guard = CFG_ENV.lock().expect("CFG_ENV lock");
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let path = tmp.path().join("config.toml");
        unsafe { std::env::set_var("XTESYNC_CONFIG", &path) };
        assert!(!path.exists(), "no config file to begin with");

        let cfg = Config::load_or_create().expect("load_or_create");
        assert!(path.exists(), "config file was created");
        assert_eq!(cfg, Config::default());
        let written = std::fs::read_to_string(&path).expect("written file");
        assert!(written.contains("upload_dir"), "{written}");

        // Once the file exists, the loaded values come from it, not from defaults.
        std::fs::write(&path, "[device]\nupload_dir = \"/Library\"\n").expect("rewrite");
        let cfg2 = Config::load_or_create().expect("reload");
        assert_eq!(cfg2.device.upload_dir, "/Library");
    }
}
