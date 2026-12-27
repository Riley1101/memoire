//! Entries: what one holds, how its file is read and written, and where it
//! is filed.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntityKind {
    Character,
    Location,
    Faction,
    Item,
}

impl EntityKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            EntityKind::Character => "character",
            EntityKind::Location => "location",
            EntityKind::Faction => "faction",
            EntityKind::Item => "item",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            EntityKind::Character => "Characters",
            EntityKind::Location => "Locations",
            EntityKind::Faction => "Factions",
            EntityKind::Item => "Items",
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "character" | "characters" => Some(EntityKind::Character),
            "location" | "locations" => Some(EntityKind::Location),
            "faction" | "factions" => Some(EntityKind::Faction),
            "item" | "items" => Some(EntityKind::Item),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum MatchMode {
    #[default]
    CaseSensitive,
    Insensitive,
    Off,
}

impl MatchMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            MatchMode::CaseSensitive => "case-sensitive",
            MatchMode::Insensitive => "insensitive",
            MatchMode::Off => "off",
        }
    }

    pub(super) fn parse(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "insensitive" | "case-insensitive" => MatchMode::Insensitive,
            "off" | "none" | "manual" => MatchMode::Off,
            _ => MatchMode::CaseSensitive,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    pub to: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub path: String,
    pub scope: Option<String>,
    pub name: String,
    pub kind: EntityKind,
    pub aliases: Vec<String>,
    pub summary: String,
    pub fields: Vec<Field>,
    pub relationships: Vec<Relationship>,
    pub match_mode: MatchMode,
    pub pinned: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityInput {
    pub scope: Option<String>,
    pub name: String,
    pub kind: EntityKind,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub fields: Vec<Field>,
    #[serde(default)]
    pub relationships: Vec<Relationship>,
    #[serde(default)]
    pub match_mode: MatchMode,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub notes: String,
}

impl Entity {
    pub(super) fn terms(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        std::iter::once(self.name.as_str())
            .chain(self.aliases.iter().map(String::as_str))
            .map(str::trim)
            .filter(|term| term.chars().count() >= 2 && seen.insert(*term))
            .collect()
    }
}

pub(super) const KNOWN_KEYS: [&str; 7] = [
    "codex",
    "aliases",
    "summary",
    "fields",
    "relationships",
    "match",
    "pinned",
];

pub(super) fn split_front_matter(content: &str) -> (Option<&str>, &str) {
    match editor_core::frontmatter::split(content) {
        Some(split) => (Some(split.inner), split.body),
        None => (None, content),
    }
}

pub(super) fn front_matter_map(content: &str) -> (Mapping, &str) {
    let (yaml, body) = split_front_matter(content);
    let map = yaml
        .and_then(|yaml| serde_yaml::from_str::<Value>(yaml).ok())
        .and_then(|value| match value {
            Value::Mapping(map) => Some(map),
            _ => None,
        });
    match map {
        Some(map) => (map, body),
        None => (Mapping::new(), content),
    }
}

pub(super) fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub(super) fn get<'a>(map: &'a Mapping, key: &str) -> Option<&'a Value> {
    map.get(Value::String(key.to_string()))
}

pub fn parse_entity(name: &str, content: &str) -> Entity {
    let (map, body) = front_matter_map(content);
    let segments: Vec<&str> = name.split('/').collect();
    let scope = match segments.first() {
        Some(&CODEX_DIR) => None,
        Some(binder) => Some(binder.to_string()),
        None => None,
    };
    let folder_kind = segments
        .iter()
        .position(|s| *s == CODEX_DIR)
        .and_then(|i| segments.get(i + 1))
        .filter(|_| segments.len() > 2)
        .and_then(|s| EntityKind::parse(s));

    let kind = get(&map, "codex")
        .and_then(scalar_string)
        .and_then(|k| EntityKind::parse(&k))
        .or(folder_kind)
        .unwrap_or(EntityKind::Character);

    let aliases = match get(&map, "aliases") {
        Some(Value::Sequence(items)) => items.iter().filter_map(scalar_string).collect(),
        Some(value) => scalar_string(value)
            .map(|s| {
                s.split(',')
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    };

    let fields = match get(&map, "fields") {
        Some(Value::Mapping(fields)) => fields
            .iter()
            .filter_map(|(k, v)| {
                Some(Field {
                    key: scalar_string(k)?,
                    value: scalar_string(v).unwrap_or_default(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };

    let relationships = match get(&map, "relationships") {
        Some(Value::Sequence(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Mapping(rel) => Some(Relationship {
                    to: get(rel, "to").and_then(scalar_string)?,
                    kind: get(rel, "kind").and_then(scalar_string).unwrap_or_default(),
                }),
                other => scalar_string(other).map(|to| Relationship {
                    to,
                    kind: String::new(),
                }),
            })
            .filter(|rel| !rel.to.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    };

    let file_stem = segments
        .last()
        .map(|s| s.strip_suffix(".md").unwrap_or(s))
        .unwrap_or_default();

    Entity {
        path: name.to_string(),
        scope,
        name: file_stem.to_string(),
        kind,
        aliases,
        summary: get(&map, "summary")
            .and_then(scalar_string)
            .unwrap_or_default(),
        fields,
        relationships,
        match_mode: get(&map, "match")
            .and_then(scalar_string)
            .map(|m| MatchMode::parse(&m))
            .unwrap_or_default(),
        pinned: matches!(get(&map, "pinned"), Some(Value::Bool(true))),
        notes: body.trim_start_matches(['\r', '\n']).trim_end().to_string(),
    }
}

pub fn render_entity(input: &EntityInput, existing: Option<&str>) -> String {
    let mut map = Mapping::new();
    let s = |v: &str| Value::String(v.to_string());

    map.insert(s("codex"), s(input.kind.as_str()));
    let aliases: Vec<Value> = input
        .aliases
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .map(s)
        .collect();
    if !aliases.is_empty() {
        map.insert(s("aliases"), Value::Sequence(aliases));
    }
    if !input.summary.trim().is_empty() {
        map.insert(s("summary"), s(input.summary.trim()));
    }
    let mut fields = Mapping::new();
    for field in &input.fields {
        let key = field.key.trim();
        if !key.is_empty() && !field.value.trim().is_empty() {
            fields.insert(s(key), s(field.value.trim()));
        }
    }
    if !fields.is_empty() {
        map.insert(s("fields"), Value::Mapping(fields));
    }
    let relationships: Vec<Value> = input
        .relationships
        .iter()
        .filter(|rel| !rel.to.trim().is_empty())
        .map(|rel| {
            let mut m = Mapping::new();
            m.insert(s("to"), s(rel.to.trim()));
            if !rel.kind.trim().is_empty() {
                m.insert(s("kind"), s(rel.kind.trim()));
            }
            Value::Mapping(m)
        })
        .collect();
    if !relationships.is_empty() {
        map.insert(s("relationships"), Value::Sequence(relationships));
    }
    if input.match_mode != MatchMode::CaseSensitive {
        map.insert(s("match"), s(input.match_mode.as_str()));
    }
    if input.pinned {
        map.insert(s("pinned"), Value::Bool(true));
    }

    if let Some(existing) = existing {
        let (old, _) = front_matter_map(existing);
        for (key, value) in old {
            let known = key.as_str().is_some_and(|k| KNOWN_KEYS.contains(&k));
            if !known {
                map.insert(key, value);
            }
        }
    }

    let yaml = serde_yaml::to_string(&Value::Mapping(map)).unwrap_or_default();
    let notes = input.notes.trim();
    if notes.is_empty() {
        format!("---\n{yaml}---\n")
    } else {
        format!("---\n{yaml}---\n\n{notes}\n")
    }
}

pub(super) fn file_stem(name: &str) -> Result<String, CodexError> {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let stem = stem.trim().trim_start_matches('.').trim().to_string();
    if stem.is_empty() {
        return Err(CodexError::Unnamed);
    }
    Ok(stem)
}

pub fn entry_path(scope: Option<&str>, kind: EntityKind, name: &str) -> Result<String, CodexError> {
    let stem = file_stem(name)?;
    if let Some(binder) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_binder(binder)?;
    }
    let base = format!("{CODEX_DIR}/{}/{stem}.{DEFAULT_EXTENSION}", kind.folder());
    Ok(match scope.map(str::trim).filter(|s| !s.is_empty()) {
        Some(binder) => format!("{binder}/{base}"),
        None => base,
    })
}

pub fn list_entities(content_dir: &Path, binder: Option<&str>) -> Result<Vec<Entity>, CodexError> {
    if let Some(binder) = binder.filter(|b| !b.is_empty()) {
        ensure_binder(binder)?;
    }
    let mut roots = Vec::new();
    if let Some(binder) = binder.filter(|b| !b.is_empty() && *b != CODEX_DIR) {
        roots.push(format!("{binder}/{CODEX_DIR}"));
    }
    roots.push(CODEX_DIR.to_string());

    let mut entities = Vec::new();
    for root in roots {
        let dir = content_dir.join(&root);
        if !crate::disk::is_dir(&dir) {
            continue;
        }
        for file in library::discover_files(&dir)? {
            let name = format!("{root}/{}", file.name);
            if is_book_name(&name) {
                continue;
            }
            match file.read_content() {
                Ok(content) => entities.push(parse_entity(&name, &content)),
                Err(e) => eprintln!("Could not read codex entry {name}: {e}"),
            }
        }
    }
    let mut seen = HashSet::new();
    entities.retain(|e| seen.insert((e.kind, e.name.to_lowercase())));
    entities.sort_by(|a, b| {
        (a.kind as u8, a.name.to_lowercase()).cmp(&(b.kind as u8, b.name.to_lowercase()))
    });
    Ok(entities)
}

pub fn save_entity(
    content_dir: &Path,
    input: &EntityInput,
    original_path: Option<&str>,
) -> Result<Entity, CodexError> {
    let target = entry_path(input.scope.as_deref(), input.kind, &input.name)?;
    let target_path = content_dir.join(&target);

    let original = original_path.filter(|p| !p.is_empty());
    if let Some(original) = original {
        ensure_relative(original)?;
        if !is_codex_name(original) {
            return Err(CodexError::NotEntry(original.to_owned()));
        }
    }
    let existing = match original {
        Some(original) => crate::disk::read_to_string(content_dir.join(original)).ok(),
        None => None,
    };

    let moving = original.is_some_and(|o| o != target);
    let case_only =
        original.is_some_and(|o| o != target && o.to_lowercase() == target.to_lowercase());
    if (original.is_none() || moving) && crate::disk::exists(&target_path) && !case_only {
        return Err(CodexError::AlreadyExists(input.name.trim().to_owned()));
    }

    let content = render_entity(input, existing.as_deref());
    if let Some(parent) = target_path.parent() {
        crate::disk::create_dir_all(parent)?;
    }
    if let (true, Some(original)) = (moving, original) {
        crate::disk::rename(content_dir.join(original), &target_path)?;
        prune_empty_dirs(content_dir, original);
    }
    crate::disk::write(&target_path, &content)?;
    Ok(parse_entity(&target, &content))
}

pub fn delete_entity(content_dir: &Path, path: &str) -> Result<(), CodexError> {
    ensure_relative(path)?;
    if !is_codex_name(path) {
        return Err(CodexError::NotEntry(path.to_owned()));
    }
    crate::disk::remove_file(content_dir.join(path))?;
    prune_empty_dirs(content_dir, path);
    Ok(())
}

pub(super) fn prune_empty_dirs(content_dir: &Path, path: &str) {
    let segments: Vec<&str> = path.split('/').collect();
    let Some(codex_at) = segments.iter().position(|s| *s == CODEX_DIR) else {
        return;
    };
    for end in (codex_at + 1..segments.len()).rev() {
        let dir = content_dir.join(segments[..end].join("/"));
        let empty = crate::disk::read_dir(&dir)
            .map(|mut d| d.next().is_none())
            .unwrap_or(false);
        if !empty || crate::disk::remove_dir(&dir).is_err() {
            break;
        }
    }
}
