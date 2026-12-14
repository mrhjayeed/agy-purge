use crate::paths::{lexical_clean, AntigravityPaths};
use crate::proto;
use crate::safety::{
    check_git_status, contains_bytes_path_boundary_streaming, contains_path_boundary,
    file_uri_to_path_string, path_to_file_uri, validate_deletable_dir, workspace_uri_matches,
    GitSafetyInfo,
};
use crate::sqlite::{self, DbMatchResult};
use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredProject {
    pub name: String,
    pub path: String,
    pub dir_exists: bool,
    pub conversation_count: usize,
    pub project_config_count: usize,
    pub workspace_storage_count: usize,
    pub log_mentions: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetSpec {
    pub raw_input: String,
    pub canonical_path: PathBuf,
    pub path_str: String,
    pub file_uri: String,
    pub basename: String,
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogScrubPlan {
    pub path: PathBuf,
    pub matching_lines: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdvisoryWarning {
    pub path: PathBuf,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirRemovalPlan {
    pub path: PathBuf,
    pub exists: bool,
    pub will_delete: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    pub git_info: Option<GitSafetyInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ProjectConfigAction {
    DeleteFile,
    TrimResources,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectConfigPlan {
    pub path: PathBuf,
    pub project_id: Option<String>,
    pub action: ProjectConfigAction,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurgePlan {
    pub target: TargetSpec,
    /// True when another discovered Antigravity workspace shares the exact same folder basename
    /// (e.g. `/home/user/projects/app` vs `/home/user/work/app`), so confirmation prompts require
    /// typing `<parent>/<basename>` instead of just `<basename>`.
    pub has_same_name_sibling: bool,
    pub db_matches: DbMatchResult,
    pub orphan_uuids: BTreeSet<String>,
    pub all_uuids: BTreeSet<String>,
    pub brain_dirs: Vec<PathBuf>,
    pub annotation_files: Vec<PathBuf>,
    pub conversation_files: Vec<PathBuf>,
    pub hub_proto_entries: usize,
    pub project_configs: Vec<ProjectConfigPlan>,
    pub workspace_storage_dirs: Vec<PathBuf>,
    pub log_scrubs: Vec<LogScrubPlan>,
    pub project_dir: DirRemovalPlan,
    pub advisory_warnings: Vec<AdvisoryWarning>,
    pub total_artifact_bytes: u64,
}

impl PurgePlan {
    pub fn is_empty(&self) -> bool {
        self.all_uuids.is_empty()
            && self.db_matches.fts_rowids.is_empty()
            && self.db_matches.parent_links_count == 0
            && self.brain_dirs.is_empty()
            && self.annotation_files.is_empty()
            && self.conversation_files.is_empty()
            && self.hub_proto_entries == 0
            && self.project_configs.is_empty()
            && self.workspace_storage_dirs.is_empty()
            && self.log_scrubs.is_empty()
            && !(self.project_dir.exists && self.project_dir.will_delete)
    }
}

/// Discover all Antigravity projects across `conversation_summaries.db`,
/// `~/.config/Antigravity*/User/workspaceStorage/*/workspace.json`, and `~/.gemini/logs/*.log`.
pub fn discover_projects(paths: &AntigravityPaths) -> Result<Vec<DiscoveredProject>> {
    let mut map: BTreeMap<String, DiscoveredProject> = BTreeMap::new();

    // 1. From SQLite `conversation_summaries.db`
    for ws in sqlite::discover_workspaces(&paths.summaries_db)? {
        let entry = ensure_project_entry(&mut map, &ws.path);
        entry.conversation_count += ws.conversation_count;
    }

    // 1b. From `~/.gemini/config/projects/*.json`
    for cfg_path in paths.project_config_files() {
        for folder_path in read_project_config_paths(&cfg_path) {
            let item = ensure_project_entry(&mut map, &folder_path);
            item.project_config_count += 1;
        }
    }

    // 2. From `~/.config/Antigravity*/User/workspaceStorage/*/workspace.json`
    for ws_root in paths.workspace_storage_dirs() {
        let Ok(entries) = fs::read_dir(&ws_root) else {
            continue;
        };
        for entry in entries.flatten() {
            let ws_json = entry.path().join("workspace.json");
            if let Some(ws_path) = read_workspace_json_path(&ws_json) {
                let item = ensure_project_entry(&mut map, &ws_path);
                item.workspace_storage_count += 1;
            }
        }
    }

    // 3. From `--add-dir=<path>` lines in `~/.gemini/logs/*.log`
    for log_path in paths.log_files() {
        let Ok(file) = File::open(&log_path) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            for dir in extract_add_dir_paths(&line) {
                let item = ensure_project_entry(&mut map, &dir);
                item.log_mentions += 1;
            }
        }
    }

    let mut list: Vec<DiscoveredProject> = map.into_values().collect();
    list.sort_by(|a, b| {
        b.conversation_count
            .cmp(&a.conversation_count)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(list)
}

fn ensure_project_entry<'a>(
    map: &'a mut BTreeMap<String, DiscoveredProject>,
    raw_path: &str,
) -> &'a mut DiscoveredProject {
    let cleaned = lexical_clean(Path::new(raw_path))
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    map.entry(cleaned.clone()).or_insert_with(|| {
        let p = Path::new(&cleaned);
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&cleaned)
            .to_string();
        DiscoveredProject {
            name,
            path: cleaned.clone(),
            dir_exists: p.is_dir(),
            conversation_count: 0,
            project_config_count: 0,
            workspace_storage_count: 0,
            log_mentions: 0,
        }
    })
}

/// Resolve a CLI `<target>` (either a filesystem path or a project name) into a `TargetSpec`.
pub fn resolve_target(
    raw: &str,
    keywords: &[String],
    paths: &AntigravityPaths,
) -> Result<TargetSpec> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Target project path or name cannot be empty");
    }

    // Handle `file://` URI input cleanly.
    let expanded = if let Some(decoded) = file_uri_to_path_string(trimmed) {
        PathBuf::from(decoded)
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        paths.home_dir.join(rest)
    } else if trimmed == "~" {
        paths.home_dir.clone()
    } else {
        PathBuf::from(trimmed)
    };

    // If the user passed a bare name (no `/`) that does NOT exist in CWD, try matching
    // against discovered Antigravity projects first.
    let resolved_path = if !trimmed.contains('/')
        && !trimmed.starts_with("file://")
        && !trimmed.starts_with('~')
        && !expanded.exists()
    {
        let discovered = discover_projects(paths)?;
        let exact_matches: Vec<&DiscoveredProject> = discovered
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(trimmed))
            .collect();

        match exact_matches.len() {
            1 => PathBuf::from(&exact_matches[0].path),
            n if n > 1 => {
                let choices = exact_matches
                    .iter()
                    .map(|p| format!("  - {}", p.path))
                    .collect::<Vec<_>>()
                    .join("\n");
                bail!(
                    "Ambiguous project name '{trimmed}' matches {n} workspaces:\n{choices}\nPass the full path instead."
                );
            }
            _ => AntigravityPaths::normalize_path(&expanded),
        }
    } else {
        AntigravityPaths::normalize_path(&expanded)
    };

    let path_str = resolved_path
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    let file_uri = path_to_file_uri(&resolved_path);
    let basename = resolved_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();

    let cleaned_keywords: Vec<String> = keywords
        .iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();

    Ok(TargetSpec {
        raw_input: raw.to_string(),
        canonical_path: resolved_path,
        path_str,
        file_uri,
        basename,
        keywords: cleaned_keywords,
    })
}

/// Scan all Antigravity storage locations and construct an immutable `PurgePlan`.
pub fn build_purge_plan(
    target: TargetSpec,
    keep_dir: bool,
    paths: &AntigravityPaths,
) -> Result<PurgePlan> {
    if !keep_dir {
        validate_deletable_dir(&target.canonical_path, paths)?;
    }

    // 1. SQLite matches
    let mut db_matches = sqlite::find_matches(
        &paths.summaries_db,
        &target.path_str,
        &target.file_uri,
        &target.basename,
        &target.keywords,
    )?;

    // 2. Sweep `brain/`, `annotations/`, `conversations/` for orphan UUIDs referencing the
    //    exact canonical workspace path or URI (equivalent to `grep -ria`).
    let mut orphan_uuids = BTreeSet::new();
    let path_bytes = target.path_str.as_bytes();
    let uri_bytes = target.file_uri.as_bytes();

    // Check `brain/<uuid>/...`
    if paths.brain_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&paths.brain_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let Some(uuid) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if db_matches.matched_ids.contains(uuid)
                    || db_matches.other_workspace_ids.contains(uuid)
                {
                    continue;
                }
                if dir_contains_target_bytes(&p, path_bytes, uri_bytes) {
                    orphan_uuids.insert(uuid.to_string());
                }
            }
        }
    }

    // Check `annotations/<uuid>.pbtxt`
    if paths.annotations_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&paths.annotations_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let Some(stem) = p.file_stem().and_then(|n| n.to_str()) else {
                    continue;
                };
                if db_matches.matched_ids.contains(stem)
                    || db_matches.other_workspace_ids.contains(stem)
                    || orphan_uuids.contains(stem)
                {
                    continue;
                }
                if file_contains_target_bytes(&p, path_bytes, uri_bytes) {
                    orphan_uuids.insert(stem.to_string());
                }
            }
        }
    }

    // Check `conversations/<uuid>.{db,pb}`
    if paths.conversations_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&paths.conversations_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let Some(uuid) = extract_conversation_uuid(&p) else {
                    continue;
                };
                if db_matches.matched_ids.contains(&uuid)
                    || db_matches.other_workspace_ids.contains(&uuid)
                    || orphan_uuids.contains(&uuid)
                {
                    continue;
                }
                if file_contains_target_bytes(&p, path_bytes, uri_bytes) {
                    orphan_uuids.insert(uuid);
                }
            }
        }
    }

    // 2b. If disk sweep found orphan UUIDs, feed them back into SQLite so any remaining
    //     `conversations_fts` chunks, `conversation_parents` links, or child subagents
    //     keyed by those orphan UUIDs are also discovered and purged.
    if !orphan_uuids.is_empty() && db_matches.db_exists {
        db_matches = sqlite::find_matches_with_seeds(
            &paths.summaries_db,
            &target.path_str,
            &target.file_uri,
            &target.basename,
            &target.keywords,
            &orphan_uuids,
        )?;
        db_matches
            .conversations
            .retain(|c| !orphan_uuids.contains(&c.conversation_id));
    }

    let mut all_uuids: BTreeSet<String> = db_matches.matched_ids.clone();
    all_uuids.extend(orphan_uuids.iter().cloned());

    // 3. Collect exact per-conversation artifact paths on disk.
    let mut brain_dirs = Vec::new();
    let mut annotation_files = Vec::new();
    let mut conversation_files = Vec::new();
    let mut total_artifact_bytes: u64 = 0;

    for uuid in &all_uuids {
        let brain = paths.brain_dir.join(uuid);
        if brain.exists() {
            total_artifact_bytes += dir_size_bytes(&brain).1;
            brain_dirs.push(brain);
        }

        let ann = paths.annotations_dir.join(format!("{uuid}.pbtxt"));
        if ann.is_file() {
            total_artifact_bytes += fs::metadata(&ann).map(|m| m.len()).unwrap_or(0);
            annotation_files.push(ann);
        }

        for ext in ["db", "pb", "db-wal", "db-shm"] {
            let conv = paths.conversations_dir.join(format!("{uuid}.{ext}"));
            if conv.is_file() {
                total_artifact_bytes += fs::metadata(&conv).map(|m| m.len()).unwrap_or(0);
                conversation_files.push(conv);
            }
        }
    }

    // 3b. Count matching entries in `~/.gemini/antigravity/agyhub_summaries_proto.pb`
    let hub_proto_entries = proto::count_matching_entries(
        &paths.hub_summaries_proto,
        &all_uuids,
        &db_matches.other_workspace_ids,
        &target.path_str,
        &target.file_uri,
    )
    .unwrap_or(0);

    // 3c. Match `~/.gemini/config/projects/*.json`
    let mut project_configs = Vec::new();
    for cfg_path in paths.project_config_files() {
        if let Some(cfg_plan) =
            inspect_project_config(&cfg_path, &target.path_str, &target.file_uri)
        {
            if cfg_plan.action == ProjectConfigAction::DeleteFile {
                total_artifact_bytes += fs::metadata(&cfg_path).map(|m| m.len()).unwrap_or(0);
            }
            project_configs.push(cfg_plan);
        }
    }

    // 4. Match `~/.config/Antigravity*/User/workspaceStorage/<hash>/`
    let mut workspace_storage_dirs = Vec::new();
    for ws_root in paths.workspace_storage_dirs() {
        let Ok(entries) = fs::read_dir(&ws_root) else {
            continue;
        };
        for entry in entries.flatten() {
            let hash_dir = entry.path();
            if !hash_dir.is_dir() {
                continue;
            }
            let ws_json = hash_dir.join("workspace.json");
            if let Some(ws_path) = read_workspace_json_path(&ws_json) {
                if workspace_uri_matches(&ws_path, &target.path_str, &target.file_uri) {
                    total_artifact_bytes += dir_size_bytes(&hash_dir).1;
                    workspace_storage_dirs.push(hash_dir);
                }
            }
        }
    }
    workspace_storage_dirs.sort();

    // 5. Count matching lines in `~/.gemini/logs/*.log`
    let mut log_scrubs = Vec::new();
    for log_path in paths.log_files() {
        let count = count_matching_log_lines(&log_path, &target, &all_uuids);
        if count > 0 {
            log_scrubs.push(LogScrubPlan {
                path: log_path,
                matching_lines: count,
            });
        }
    }

    // 6. Inspect target project directory on disk
    let dir_exists = target.canonical_path.is_dir();
    let (file_count, total_bytes, git_info) = if dir_exists {
        let (fc, tb) = dir_size_bytes(&target.canonical_path);
        let git = check_git_status(&target.canonical_path);
        (fc, tb, Some(git))
    } else {
        (0, 0, None)
    };

    let project_dir = DirRemovalPlan {
        path: target.canonical_path.clone(),
        exists: dir_exists,
        will_delete: dir_exists && !keep_dir,
        file_count,
        total_bytes,
        git_info,
    };

    // Check whether another discovered workspace shares the exact same basename.
    let has_same_name_sibling = !target.basename.is_empty()
        && discover_projects(paths)
            .unwrap_or_default()
            .iter()
            .any(|p| {
                p.name.eq_ignore_ascii_case(&target.basename)
                    && p.path.trim_end_matches('/') != target.path_str
            });

    // 7. Advisory warnings (never auto-edited): `~/.gemini/GEMINI.md` and `globalStorage/state.vscdb`
    let advisory_warnings = collect_advisory_warnings(paths, &target);

    Ok(PurgePlan {
        target,
        has_same_name_sibling,
        db_matches,
        orphan_uuids,
        all_uuids,
        brain_dirs,
        annotation_files,
        conversation_files,
        hub_proto_entries,
        project_configs,
        workspace_storage_dirs,
        log_scrubs,
        project_dir,
        advisory_warnings,
        total_artifact_bytes,
    })
}

pub fn collect_advisory_warnings(
    paths: &AntigravityPaths,
    target: &TargetSpec,
) -> Vec<AdvisoryWarning> {
    let mut warnings = Vec::new();

    // Check `~/.gemini/GEMINI.md`
    if paths.global_instructions.is_file() {
        if let Ok(content) = fs::read_to_string(&paths.global_instructions) {
            let mut matched_lines = Vec::new();
            let lower_kws: Vec<String> = target
                .keywords
                .iter()
                .map(|k| k.to_ascii_lowercase())
                .collect();

            for (idx, line) in content.lines().enumerate() {
                let path_hit = contains_path_boundary(line, &target.path_str)
                    || contains_path_boundary(line, &target.file_uri)
                    || (!target.basename.is_empty()
                        && contains_standalone_name(line, &target.basename));
                let kw_hit = lower_kws
                    .iter()
                    .any(|kw| line.to_ascii_lowercase().contains(kw));
                if path_hit || kw_hit {
                    matched_lines.push(idx + 1);
                }
            }

            if !matched_lines.is_empty() {
                let line_list = matched_lines
                    .iter()
                    .take(10)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let suffix = if matched_lines.len() > 10 {
                    ", ..."
                } else {
                    ""
                };
                warnings.push(AdvisoryWarning {
                    path: paths.global_instructions.clone(),
                    detail: format!(
                        "Global instructions reference this project on line(s): {line_list}{suffix} (not auto-edited; review manually)"
                    ),
                });
            }
        }
    }

    // Check `~/.config/Antigravity*/User/globalStorage/state.vscdb`
    let path_bytes = target.path_str.as_bytes();
    let uri_bytes = target.file_uri.as_bytes();
    for state_db in paths.global_storage_dbs() {
        if file_contains_target_bytes(&state_db, path_bytes, uri_bytes) {
            warnings.push(AdvisoryWarning {
                path: state_db,
                detail: "IDE globalStorage/state.vscdb still references this workspace (e.g. recently opened list; not auto-edited for IDE safety)".to_string(),
            });
        }
    }

    warnings
}

/// Match a standalone project name (not preceded by `/`, so `/home/user/work/same-name` does
/// NOT trigger a false advisory warning when purging `/home/user/projects/same-name`).
fn contains_standalone_name(line: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let bytes = line.as_bytes();
    let nlen = name.len();
    let mut start = 0;
    while let Some(rel) = line[start..].find(name) {
        let idx = start + rel;
        let end = idx + nlen;
        let left_ok = idx == 0
            || matches!(
                bytes[idx - 1],
                b' ' | b'\t' | b'"' | b'\'' | b'`' | b'(' | b'[' | b'{' | b':' | b',' | b'='
            );
        let right_ok = end == bytes.len()
            || matches!(
                bytes[end],
                b' ' | b'\t'
                    | b'"'
                    | b'\''
                    | b'`'
                    | b')'
                    | b']'
                    | b'}'
                    | b':'
                    | b','
                    | b'.'
                    | b';'
                    | b'!'
                    | b'?'
            );
        if left_ok && right_ok {
            return true;
        }
        start = idx + line[idx..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

pub fn line_matches_target(line: &str, target: &TargetSpec, uuids: &BTreeSet<String>) -> bool {
    if contains_path_boundary(line, &target.path_str)
        || contains_path_boundary(line, &target.file_uri)
    {
        return true;
    }

    if uuids.iter().any(|u| line.contains(u.as_str())) {
        return true;
    }

    if !target.keywords.is_empty() {
        // Never use `--keyword` to scrub a log line whose `--add-dir=` flag explicitly points
        // solely to a *different* workspace (e.g. `acme-prototype-v2`).
        let line_dirs = extract_add_dir_paths(line);
        let explicitly_other_workspace = !line_dirs.is_empty()
            && !line_dirs
                .iter()
                .any(|d| workspace_uri_matches(d, &target.path_str, &target.file_uri));
        if !explicitly_other_workspace {
            let lower = line.to_ascii_lowercase();
            if target
                .keywords
                .iter()
                .any(|kw| !kw.is_empty() && lower.contains(&kw.to_ascii_lowercase()))
            {
                return true;
            }
        }
    }

    false
}

fn count_matching_log_lines(
    log_path: &Path,
    target: &TargetSpec,
    uuids: &BTreeSet<String>,
) -> usize {
    let Ok(file) = File::open(log_path) else {
        return 0;
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|line| line_matches_target(line, target, uuids))
        .count()
}

pub fn read_workspace_json_path(ws_json: &Path) -> Option<String> {
    let content = fs::read_to_string(ws_json).ok()?;
    let val: Value = serde_json::from_str(&content).ok()?;
    let uri = val
        .get("folder")
        .and_then(|v| v.as_str())
        .or_else(|| val.get("workspace").and_then(|v| v.as_str()))?;
    Some(file_uri_to_path_string(uri).unwrap_or_else(|| uri.to_string()))
}

/// Extract all folder/workspace paths from `~/.gemini/config/projects/<uuid>.json`.
pub fn read_project_config_paths(cfg_json: &Path) -> Vec<String> {
    let Ok(content) = fs::read_to_string(cfg_json) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(resources) = val
        .get("projectResources")
        .and_then(|pr| pr.get("resources"))
        .and_then(|r| r.as_array())
    {
        for item in resources {
            if let Some(uri) = resource_uri(item) {
                out.push(file_uri_to_path_string(uri).unwrap_or_else(|| uri.to_string()));
            }
        }
    }
    out
}

pub fn resource_uri(item: &Value) -> Option<&str> {
    item.get("folderUri")
        .and_then(|v| v.as_str())
        .or_else(|| item.get("workspaceUri").and_then(|v| v.as_str()))
        .or_else(|| item.get("uri").and_then(|v| v.as_str()))
}

fn inspect_project_config(
    cfg_json: &Path,
    target_path: &str,
    target_uri: &str,
) -> Option<ProjectConfigPlan> {
    let content = fs::read_to_string(cfg_json).ok()?;
    let val: Value = serde_json::from_str(&content).ok()?;
    let project_id = val.get("id").and_then(|v| v.as_str()).map(str::to_string);

    let resources = val
        .get("projectResources")
        .and_then(|pr| pr.get("resources"))
        .and_then(|r| r.as_array())?;

    let mut matched_count = 0usize;
    let mut total_count = 0usize;
    for item in resources {
        if let Some(uri) = resource_uri(item) {
            total_count += 1;
            if workspace_uri_matches(uri, target_path, target_uri) {
                matched_count += 1;
            }
        }
    }

    if matched_count == 0 {
        return None;
    }

    let action = if matched_count >= total_count {
        ProjectConfigAction::DeleteFile
    } else {
        ProjectConfigAction::TrimResources
    };

    Some(ProjectConfigPlan {
        path: cfg_json.to_path_buf(),
        project_id,
        action,
    })
}

fn extract_add_dir_paths(line: &str) -> Vec<String> {
    let mut results = Vec::new();
    let needle = "--add-dir=";
    let mut rest = line;
    while let Some(idx) = rest.find(needle) {
        let after = &rest[idx + needle.len()..];
        let token = if let Some(quoted) = after.strip_prefix('"') {
            quoted.split('"').next().unwrap_or("")
        } else if let Some(quoted) = after.strip_prefix('\'') {
            quoted.split('\'').next().unwrap_or("")
        } else {
            after
                .split(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ']' | '}' | ';' | '\0')
                })
                .next()
                .unwrap_or("")
        };
        let cleaned = token.trim_end_matches('/');
        if !cleaned.is_empty() && cleaned.starts_with('/') {
            results.push(cleaned.to_string());
        }
        rest = after;
    }
    results
}

fn extract_conversation_uuid(path: &Path) -> Option<String> {
    let fname = path.file_name()?.to_str()?;
    for suffix in [".db-wal", ".db-shm", ".db", ".pb"] {
        if let Some(stem) = fname.strip_suffix(suffix) {
            if !stem.is_empty() {
                return Some(stem.to_string());
            }
        }
    }
    None
}

fn dir_contains_target_bytes(dir: &Path, path_bytes: &[u8], uri_bytes: &[u8]) -> bool {
    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file()
            && file_contains_target_bytes(entry.path(), path_bytes, uri_bytes)
        {
            return true;
        }
    }
    false
}

/// Streaming byte-slice search across arbitrarily large binary or text files (equivalent
/// to `grep -a`, with overlap across chunk boundaries so matches are never split and
/// chunk-end prefix collisions like `acme-prototype` + `-v2` never false-positive).
pub fn file_contains_target_bytes(path: &Path, path_bytes: &[u8], uri_bytes: &[u8]) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let max_needle = path_bytes.len().max(uri_bytes.len()).max(1);
    // Keep 4 extra bytes of left context (covers 3-byte protobuf tag+varint header + 1 byte)
    // so deferred end-of-chunk matches always have full left & right context on the next read.
    let overlap = max_needle + 4;
    let chunk_size = 64 * 1024;
    let mut buf = vec![0u8; chunk_size + overlap];
    let mut carry = 0usize;

    loop {
        let read_n = match file.read(&mut buf[carry..carry + chunk_size]) {
            Ok(0) => {
                let slice = &buf[..carry];
                return contains_bytes_path_boundary_streaming(slice, path_bytes, true)
                    || contains_bytes_path_boundary_streaming(slice, uri_bytes, true);
            }
            Ok(n) => n,
            Err(_) => return false,
        };
        let total = carry + read_n;
        let slice = &buf[..total];

        if contains_bytes_path_boundary_streaming(slice, path_bytes, false)
            || contains_bytes_path_boundary_streaming(slice, uri_bytes, false)
        {
            return true;
        }

        if total > overlap {
            buf.copy_within(total - overlap..total, 0);
            carry = overlap;
        } else {
            carry = total;
        }
    }
}

pub fn dir_size_bytes(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            files += 1;
            bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    (files, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_name_handles_multibyte_utf8_without_panic() {
        assert!(!contains_standalone_name(
            "Notes for über-app-v2 and проект-2",
            "über-app"
        ));
        assert!(contains_standalone_name(
            "Notes for über-app-v2 and `über-app`.",
            "über-app"
        ));
    }

    #[test]
    fn extract_add_dir_strips_json_punctuation() {
        let json_line = r#"{"args":["agy","--add-dir=/home/user/projects/demo/","--hub"]}"#;
        assert_eq!(
            extract_add_dir_paths(json_line),
            vec!["/home/user/projects/demo".to_string()]
        );
    }
}
