use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

const RESERVED_IDS: &[&str] = &["api", "mcp", "_dscr", "plugins", "assets"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginNav {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaticMountSpec {
    pub url_prefix: String,
    pub rel_dir: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginManifest {
    #[serde(default)]
    pub schema_version: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub spa_fallback: Option<bool>,
    #[serde(default)]
    pub nav: Option<PluginNav>,
    #[serde(default)]
    pub static_mounts: Vec<StaticMountSpec>,
    #[serde(default)]
    pub config: Value,
}

#[derive(Debug, Clone)]
pub struct MountedStaticMount {
    pub url_prefix: String,
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct MountedPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub root_dir: PathBuf,
    pub entry: String,
    pub spa_fallback: bool,
    pub nav: PluginNav,
    pub static_mounts: Vec<MountedStaticMount>,
    pub config: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub mount_url: String,
    pub is_default: bool,
    pub nav: PluginNav,
    pub config: Value,
}

#[derive(Debug, Clone, Default)]
pub struct PluginRegistry {
    order: Vec<String>,
    by_id: HashMap<String, MountedPlugin>,
}

impl PluginRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn load(specs: &[String]) -> Result<Self> {
        let mut reg = Self::default();
        for spec in specs {
            let plugin = load_one_plugin(spec)?;
            if reg.by_id.contains_key(&plugin.id) {
                bail!("duplicate plugin id '{}'", plugin.id);
            }
            reg.order.push(plugin.id.clone());
            reg.by_id.insert(plugin.id.clone(), plugin);
        }
        Ok(reg)
    }

    pub fn get(&self, id: &str) -> Option<&MountedPlugin> {
        self.by_id.get(id)
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn list_info(&self, default_ui: Option<&str>) -> Vec<PluginInfo> {
        let mut items: Vec<PluginInfo> = self
            .order
            .iter()
            .filter_map(|id| self.by_id.get(id))
            .map(|p| {
                let is_default = default_ui == Some(p.id.as_str());
                PluginInfo {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    version: p.version.clone(),
                    description: p.description.clone(),
                    mount_url: format!("/plugins/{}/", p.id),
                    is_default,
                    nav: p.nav.clone(),
                    config: p.config.clone(),
                }
            })
            .collect();
        items.sort_by(|a, b| a.nav.order.cmp(&b.nav.order).then(a.id.cmp(&b.id)));
        items
    }

    pub fn resolve_asset(
        &self,
        plugin_id: &str,
        rel_path: &str,
    ) -> Option<(&'static str, Vec<u8>, bool)> {
        let plugin = self.by_id.get(plugin_id)?;
        let cleaned = sanitize_rel_path(rel_path)?;

        // 1. Check declared read-only static mounts first (e.g., reports/)
        for mount in &plugin.static_mounts {
            let prefix_slash = format!("{}/", mount.url_prefix);
            if cleaned == mount.url_prefix || cleaned.starts_with(&prefix_slash) {
                let sub = cleaned
                    .strip_prefix(&prefix_slash)
                    .unwrap_or("")
                    .trim_start_matches('/');
                let sub_path = if sub.is_empty() { "index.html" } else { sub };
                return read_contained_file(&mount.base_dir, sub_path);
            }
        }

        // 2. Resolve inside plugin root directory
        let candidate = if cleaned.is_empty() {
            plugin.entry.as_str()
        } else {
            cleaned.as_str()
        };
        if let Some(found) = read_contained_file(&plugin.root_dir, candidate) {
            return Some(found);
        }

        // 3. Optional SPA fallback for extensionless routes
        if plugin.spa_fallback && !looks_like_static_asset(&cleaned) {
            return read_contained_file(&plugin.root_dir, &plugin.entry);
        }

        None
    }
}

fn load_one_plugin(spec: &str) -> Result<MountedPlugin> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        bail!("empty --plugin specification");
    }
    let (explicit_id, raw_dir) = if let Some((id_part, dir_part)) = trimmed.split_once('=') {
        // Avoid misinterpreting paths without an explicit id; id must be simple chars without '/'
        if !id_part.contains('/') && !id_part.contains('\\') && !id_part.is_empty() {
            (Some(id_part.trim().to_string()), dir_part.trim())
        } else {
            (None, trimmed)
        }
    } else {
        (None, trimmed)
    };

    let dir_path = PathBuf::from(raw_dir);
    if !dir_path.is_dir() {
        bail!(
            "plugin directory does not exist or is not a directory: {}",
            dir_path.display()
        );
    }
    let root_dir = std::fs::canonicalize(&dir_path)
        .with_context(|| format!("failed to canonicalize plugin dir {}", dir_path.display()))?;

    let manifest_path = root_dir.join("dscr-plugin.json");
    let manifest: PluginManifest = if manifest_path.is_file() {
        let raw = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed to read {}", manifest_path.display()))?;
        serde_json::from_str(&raw)
            .with_context(|| format!("invalid JSON in {}", manifest_path.display()))?
    } else {
        PluginManifest::default()
    };

    let inferred_id = root_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("plugin")
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();

    let id = explicit_id
        .or(manifest.id)
        .unwrap_or(inferred_id)
        .trim()
        .to_ascii_lowercase();
    validate_plugin_id(&id)?;

    let entry = manifest
        .entry
        .unwrap_or_else(|| "index.html".into())
        .trim_start_matches('/')
        .to_string();
    if sanitize_rel_path(&entry).is_none() || entry.is_empty() {
        bail!("invalid plugin entry '{entry}' for plugin '{id}'");
    }

    let mut static_mounts = Vec::new();
    for m in manifest.static_mounts {
        let prefix = m.url_prefix.trim().trim_matches('/').to_string();
        if prefix.is_empty() || sanitize_rel_path(&prefix).is_none() {
            bail!(
                "invalid static_mount url_prefix '{}' in plugin '{}'",
                m.url_prefix,
                id
            );
        }
        let joined = root_dir.join(&m.rel_dir);
        static_mounts.push(MountedStaticMount {
            url_prefix: prefix,
            base_dir: joined,
        });
    }

    let name = manifest.name.unwrap_or_else(|| id.clone());
    let version = manifest.version.unwrap_or_else(|| "0.1.0".into());
    let description = manifest.description.unwrap_or_default();
    let spa_fallback = manifest.spa_fallback.unwrap_or(true);
    let mut nav = manifest.nav.unwrap_or_default();
    if nav.label.is_none() {
        nav.label = Some(name.clone());
    }

    Ok(MountedPlugin {
        id,
        name,
        version,
        description,
        root_dir,
        entry,
        spa_fallback,
        nav,
        static_mounts,
        config: manifest.config,
    })
}

pub fn validate_plugin_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 32 {
        bail!("plugin id '{id}' must be 1..=32 characters");
    }
    let first = id.as_bytes()[0];
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        bail!("plugin id '{id}' must start with a lowercase letter or digit");
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        bail!("plugin id '{id}' may only contain [a-z0-9_-]");
    }
    if RESERVED_IDS.contains(&id) {
        bail!("plugin id '{id}' is reserved");
    }
    Ok(())
}

fn sanitize_rel_path(raw: &str) -> Option<String> {
    if raw.contains('\0') || raw.contains('\\') {
        return None;
    }
    let trimmed = raw.trim_start_matches('/');
    let mut parts = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_str()?;
                if s == ".." || s.is_empty() {
                    return None;
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn read_contained_file(base_dir: &Path, rel_path: &str) -> Option<(&'static str, Vec<u8>, bool)> {
    let base_canon = std::fs::canonicalize(base_dir).ok()?;
    let joined = base_canon.join(rel_path);
    let target_canon = std::fs::canonicalize(&joined).ok()?;
    if !target_canon.starts_with(&base_canon) || !target_canon.is_file() {
        return None;
    }
    let bytes = std::fs::read(&target_canon).ok()?;
    let mime = guess_mime(target_canon.to_str().unwrap_or(rel_path));
    let is_html = mime.starts_with("text/html");
    Some((mime, bytes, is_html))
}

fn looks_like_static_asset(rel_path: &str) -> bool {
    let last = rel_path.rsplit('/').next().unwrap_or(rel_path);
    if let Some((_, ext)) = last.rsplit_once('.') {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "js" | "mjs"
                | "css"
                | "json"
                | "map"
                | "svg"
                | "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "ico"
                | "woff"
                | "woff2"
                | "ttf"
                | "wasm"
                | "txt"
                | "md"
        )
    } else {
        false
    }
}

pub fn guess_mime(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".json") || lower.ends_with(".webmanifest") {
        "application/json; charset=utf-8"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".ico") {
        "image/x-icon"
    } else if lower.ends_with(".woff2") {
        "font/woff2"
    } else if lower.ends_with(".wasm") {
        "application/wasm"
    } else if lower.ends_with(".md") {
        "text/markdown; charset=utf-8"
    } else if lower.ends_with(".txt") || lower.ends_with(".log") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}
