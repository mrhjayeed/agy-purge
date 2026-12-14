use crate::safety::{contains_path_boundary, file_uri_to_path_string, workspace_uri_matches};
use anyhow::{Context, Result};
use rusqlite::{backup::Backup, params_from_iter, Connection, OpenFlags};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct MatchedConversation {
    pub conversation_id: String,
    pub title: Option<String>,
    pub workspace_uris: Option<String>,
    pub match_reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DbMatchResult {
    pub db_exists: bool,
    pub conversations: Vec<MatchedConversation>,
    pub matched_ids: BTreeSet<String>,
    /// Conversation IDs explicitly owned by a DIFFERENT workspace in `conversation_summaries`.
    /// Used by the orphan artifact scanner so mentioning project A's path inside project B's
    /// transcript never causes project B's conversation to be swept as an orphan.
    #[serde(skip_serializing)]
    pub other_workspace_ids: BTreeSet<String>,
    pub fts_rowids: Vec<i64>,
    pub parent_links_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredWorkspaceDb {
    pub path: String,
    pub conversation_count: usize,
}

#[derive(Debug, Clone, Default)]
struct SchemaInfo {
    has_summaries: bool,
    summaries_cols: BTreeSet<String>,
    has_fts: bool,
    fts_cols: BTreeSet<String>,
    has_parents: bool,
    parents_cols: BTreeSet<String>,
}

fn inspect_schema(conn: &Connection) -> Result<SchemaInfo> {
    let mut info = SchemaInfo::default();
    let mut stmt =
        conn.prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view')")?;
    let tables: BTreeSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .filter_map(|r| r.ok())
        .collect();

    if tables.contains("conversation_summaries") {
        info.has_summaries = true;
        info.summaries_cols = table_columns(conn, "conversation_summaries")?;
    }
    if tables.contains("conversations_fts") {
        info.has_fts = true;
        info.fts_cols = table_columns(conn, "conversations_fts")?;
    }
    if tables.contains("conversation_parents") {
        info.has_parents = true;
        info.parents_cols = table_columns(conn, "conversation_parents")?;
    }
    Ok(info)
}

fn table_columns(conn: &Connection, table: &str) -> Result<BTreeSet<String>> {
    // Table names are strictly internal constants from `inspect_schema`.
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&sql)?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(cols)
}

/// Extract distinct workspace paths and conversation counts from `conversation_summaries.db`.
pub fn discover_workspaces(db_path: &Path) -> Result<Vec<DiscoveredWorkspaceDb>> {
    if !db_path.is_file() {
        return Ok(Vec::new());
    }

    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Failed to open {} read-only", db_path.display()))?;

    let schema = inspect_schema(&conn)?;
    if !schema.has_summaries || !schema.summaries_cols.contains("workspace_uris") {
        return Ok(Vec::new());
    }

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT workspace_uris FROM conversation_summaries WHERE workspace_uris IS NOT NULL AND workspace_uris != ''",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;

    for raw in rows.flatten() {
        let mut seen_in_row = BTreeSet::new();
        for uri in extract_workspace_uris(&raw) {
            let normalized = file_uri_to_path_string(&uri).unwrap_or(uri);
            let normalized = normalized.trim_end_matches('/').to_string();
            if !normalized.is_empty() && seen_in_row.insert(normalized.clone()) {
                *counts.entry(normalized).or_insert(0) += 1;
            }
        }
    }

    Ok(counts
        .into_iter()
        .map(|(path, conversation_count)| DiscoveredWorkspaceDb {
            path,
            conversation_count,
        })
        .collect())
}

/// Parse `workspace_uris` which may be stored as a JSON array (`["file:///..."]`),
/// a newline/comma-separated list, or a single URI/path string.
pub fn extract_workspace_uris(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    if trimmed.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
            return arr
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }

    trimmed
        .split(['\n', ',', ';'])
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Find all matching conversations, transitive child subagents, parent links, and FTS rows.
pub fn find_matches(
    db_path: &Path,
    target_path: &str,
    target_uri: &str,
    target_basename: &str,
    keywords: &[String],
) -> Result<DbMatchResult> {
    find_matches_with_seeds(
        db_path,
        target_path,
        target_uri,
        target_basename,
        keywords,
        &BTreeSet::new(),
    )
}

#[derive(Debug, Clone)]
struct RawSummaryRow {
    id: String,
    title: Option<String>,
    uris: Option<String>,
    preview: Option<String>,
}

/// Same as [`find_matches`], additionally seeding `extra_seed_ids` (such as orphan UUIDs
/// discovered on disk whose `conversation_summaries` row was already removed) so any
/// remaining `conversations_fts` chunks, `conversation_parents` links, and child subagents
/// tied to those UUIDs are also discovered and purged.
pub fn find_matches_with_seeds(
    db_path: &Path,
    target_path: &str,
    target_uri: &str,
    target_basename: &str,
    keywords: &[String],
    extra_seed_ids: &BTreeSet<String>,
) -> Result<DbMatchResult> {
    if !db_path.is_file() {
        return Ok(DbMatchResult {
            db_exists: false,
            ..Default::default()
        });
    }

    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Failed to open {} read-only", db_path.display()))?;

    let schema = inspect_schema(&conn)?;
    let mut result = DbMatchResult {
        db_exists: true,
        ..Default::default()
    };

    let lower_keywords: Vec<String> = keywords
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .collect();

    let mut summary_rows: Vec<RawSummaryRow> = Vec::new();
    let mut all_summaries: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    let mut children_by_parent: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut all_edges: Vec<(String, String)> = Vec::new();

    if schema.has_summaries && schema.summaries_cols.contains("conversation_id") {
        let has_title = schema.summaries_cols.contains("title");
        let has_uris = schema.summaries_cols.contains("workspace_uris");
        let has_preview = schema.summaries_cols.contains("preview");
        let has_parent_col = schema.summaries_cols.contains("parent_conversation_id");

        let title_expr = if has_title { "title" } else { "NULL" };
        let uris_expr = if has_uris { "workspace_uris" } else { "NULL" };
        let preview_expr = if has_preview { "preview" } else { "NULL" };
        let parent_expr = if has_parent_col {
            "parent_conversation_id"
        } else {
            "NULL"
        };

        let sql = format!(
            "SELECT conversation_id, {title_expr}, {uris_expr}, {preview_expr}, {parent_expr} FROM conversation_summaries"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;

        for row in rows.flatten() {
            let (id, title, uris, preview, parent_id) = row;
            if let Some(pid) = parent_id {
                let trimmed_pid = pid.trim();
                if !trimmed_pid.is_empty() {
                    children_by_parent
                        .entry(trimmed_pid.to_string())
                        .or_default()
                        .push(id.clone());
                }
            }
            all_summaries.insert(id.clone(), (title.clone(), uris.clone()));
            summary_rows.push(RawSummaryRow {
                id,
                title,
                uris,
                preview,
            });
        }
    }

    if schema.has_parents
        && schema.parents_cols.contains("conversation_id")
        && schema.parents_cols.contains("parent_id")
    {
        let mut stmt =
            conn.prepare("SELECT conversation_id, parent_id FROM conversation_parents")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for (child, parent) in rows.flatten() {
            children_by_parent
                .entry(parent.clone())
                .or_default()
                .push(child.clone());
            all_edges.push((child, parent));
        }
    }

    // Pass 1: Direct workspace URI ownership from `conversation_summaries` + `extra_seed_ids`.
    let mut explicit_target_ids: BTreeSet<String> = BTreeSet::new();
    for row in &summary_rows {
        let mut uri_matched = false;
        let mut has_other_workspace = false;

        if let Some(ref uri_str) = row.uris {
            let extracted = extract_workspace_uris(uri_str);
            uri_matched = extracted
                .iter()
                .any(|u| workspace_uri_matches(u, target_path, target_uri))
                || workspace_uri_matches(uri_str, target_path, target_uri);
            if !uri_matched && !extracted.is_empty() {
                has_other_workspace = true;
            }
        }

        if uri_matched {
            explicit_target_ids.insert(row.id.clone());
            result.matched_ids.insert(row.id.clone());
            result.conversations.push(MatchedConversation {
                conversation_id: row.id.clone(),
                title: row.title.clone(),
                workspace_uris: row.uris.clone(),
                match_reason: "workspace URI match".to_string(),
            });
        } else if has_other_workspace {
            result.other_workspace_ids.insert(row.id.clone());
        } else if extra_seed_ids.contains(&row.id) {
            explicit_target_ids.insert(row.id.clone());
            result.matched_ids.insert(row.id.clone());
            result.conversations.push(MatchedConversation {
                conversation_id: row.id.clone(),
                title: row.title.clone(),
                workspace_uris: row.uris.clone(),
                match_reason: "orphan artifact match".to_string(),
            });
        }
    }

    // Seed any disk-orphan UUIDs whose `conversation_summaries` row no longer exists.
    for seed in extra_seed_ids {
        if !all_summaries.contains_key(seed) && !result.other_workspace_ids.contains(seed) {
            result.matched_ids.insert(seed.clone());
        }
    }

    // Pass 2a: Propagate `other_workspace_ids` transitively down `children_by_parent` so
    // subagents spawned by *other* workspaces (which often have empty `workspace_uris`)
    // inherit their parent's workspace protection.
    {
        let mut queue: VecDeque<String> = result.other_workspace_ids.iter().cloned().collect();
        while let Some(curr) = queue.pop_front() {
            if let Some(children) = children_by_parent.get(&curr) {
                for child in children {
                    if !explicit_target_ids.contains(child)
                        && result.other_workspace_ids.insert(child.clone())
                    {
                        queue.push_back(child.clone());
                    }
                }
            }
        }
    }

    // Helper to propagate `result.matched_ids` transitively to descendant subagents.
    let expand_matched_children = |res: &mut DbMatchResult, seeds: Vec<String>| {
        let mut queue: VecDeque<String> = seeds.into_iter().collect();
        while let Some(curr) = queue.pop_front() {
            if let Some(children) = children_by_parent.get(&curr) {
                for child in children {
                    if !res.other_workspace_ids.contains(child)
                        && res.matched_ids.insert(child.clone())
                    {
                        let (title, uris) =
                            all_summaries.get(child).cloned().unwrap_or((None, None));
                        res.conversations.push(MatchedConversation {
                            conversation_id: child.clone(),
                            title,
                            workspace_uris: uris,
                            match_reason: format!("subagent child of {curr}"),
                        });
                        queue.push_back(child.clone());
                    }
                }
            }
        }
    };

    // Pass 2b: Propagate direct target matches to their subagents.
    let initial_matched: Vec<String> = result.matched_ids.iter().cloned().collect();
    expand_matched_children(&mut result, initial_matched);

    // Pass 3: Apply fallback preview-path and `--keyword` matching ONLY to conversations
    // that are neither matched nor owned (directly or via parent) by another workspace.
    let mut newly_matched: Vec<String> = Vec::new();
    for row in &summary_rows {
        if result.matched_ids.contains(&row.id) || result.other_workspace_ids.contains(&row.id) {
            continue;
        }

        let mut reason: Option<String> = None;
        if let Some(ref prev) = row.preview {
            if contains_path_boundary(prev, target_path) || contains_path_boundary(prev, target_uri)
            {
                reason = Some("workspace path in preview".to_string());
            }
        }

        if reason.is_none() && !lower_keywords.is_empty() {
            for kw in &lower_keywords {
                let in_title = row
                    .title
                    .as_deref()
                    .map(|t| t.to_ascii_lowercase().contains(kw))
                    .unwrap_or(false);
                let in_prev = row
                    .preview
                    .as_deref()
                    .map(|p| p.to_ascii_lowercase().contains(kw))
                    .unwrap_or(false);
                if in_title || in_prev {
                    reason = Some(format!("keyword '{kw}'"));
                    break;
                }
            }
        }

        if let Some(match_reason) = reason {
            result.matched_ids.insert(row.id.clone());
            result.conversations.push(MatchedConversation {
                conversation_id: row.id.clone(),
                title: row.title.clone(),
                workspace_uris: row.uris.clone(),
                match_reason,
            });
            newly_matched.push(row.id.clone());
        }
    }

    if !newly_matched.is_empty() {
        expand_matched_children(&mut result, newly_matched);
    }

    result.parent_links_count = all_edges
        .iter()
        .filter(|(c, p)| result.matched_ids.contains(c) || result.matched_ids.contains(p))
        .count();

    // Match rows in `conversations_fts`.
    // Note: Never match by bare `target_basename` alone, because two different workspaces can
    // share the exact same folder name (e.g. `/home/user/projects/app` vs `/home/user/work/app`).
    let _ = target_basename;
    if schema.has_fts {
        let candidate_cols: Vec<String> = [
            "conversation_id",
            "workspace",
            "project",
            "title",
            "user_body",
            "agent_body",
        ]
        .iter()
        .filter(|c| schema.fts_cols.contains(**c))
        .map(|c| (*c).to_string())
        .collect();

        if !candidate_cols.is_empty() {
            let select_list = candidate_cols.join(", ");
            let sql = format!("SELECT rowid, {select_list} FROM conversations_fts");
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;

            while let Some(row) = rows.next()? {
                let rowid: i64 = row.get(0)?;
                let mut vals: Vec<(&str, String)> = Vec::with_capacity(candidate_cols.len());
                for (idx, col) in candidate_cols.iter().enumerate() {
                    if let Some(text) = row.get::<_, Option<String>>(idx + 1).ok().flatten() {
                        vals.push((col.as_str(), text));
                    }
                }

                // 1. Authoritative check: `conversation_id` (if present and non-empty).
                if let Some((_, cid)) = vals
                    .iter()
                    .find(|(c, v)| *c == "conversation_id" && !v.trim().is_empty())
                {
                    if result.matched_ids.contains(cid) {
                        result.fts_rowids.push(rowid);
                        continue;
                    }
                    if result.other_workspace_ids.contains(cid) {
                        // Explicitly owned by another workspace (even if it shares the same basename!).
                        continue;
                    }
                }

                // 2. Check explicit `workspace` / `project` path or URI columns.
                let mut matched = false;
                let mut belongs_to_other_workspace = false;

                for (col, text) in &vals {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    match *col {
                        "workspace" => {
                            if workspace_uri_matches(trimmed, target_path, target_uri) {
                                matched = true;
                                break;
                            } else {
                                belongs_to_other_workspace = true;
                            }
                        }
                        "project" => {
                            if workspace_uri_matches(trimmed, target_path, target_uri) {
                                matched = true;
                                break;
                            } else if trimmed.contains('/') || trimmed.starts_with("file://") {
                                belongs_to_other_workspace = true;
                            }
                        }
                        _ => {}
                    }
                }

                if belongs_to_other_workspace && !matched {
                    continue;
                }

                // 3. Only match body/title canonical path references or `--keyword` on rows NOT
                // explicitly owned by another workspace.
                if !matched {
                    for (col, text) in &vals {
                        if !matches!(*col, "conversation_id" | "workspace" | "project")
                            && (contains_path_boundary(text, target_path)
                                || contains_path_boundary(text, target_uri))
                        {
                            matched = true;
                            break;
                        }
                    }
                }

                if !matched && !lower_keywords.is_empty() {
                    for (_, text) in &vals {
                        let lower = text.to_ascii_lowercase();
                        if lower_keywords.iter().any(|kw| lower.contains(kw)) {
                            matched = true;
                            break;
                        }
                    }
                }

                if matched {
                    result.fts_rowids.push(rowid);
                }
            }
        }
    }

    result
        .conversations
        .sort_by(|a, b| a.conversation_id.cmp(&b.conversation_id));

    Ok(result)
}

/// Create a consistent snapshot backup of `conversation_summaries.db` using SQLite's
/// Online Backup API (handles WAL journals safely).
pub fn backup_database(src: &Path, dst: &Path) -> Result<()> {
    let src_conn = Connection::open_with_flags(
        src,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Failed to open {} for backup", src.display()))?;

    if dst.exists() {
        let _ = fs::remove_file(dst);
    }

    let mut dst_conn = Connection::open(dst)
        .with_context(|| format!("Failed to create backup DB at {}", dst.display()))?;

    let backup = Backup::new(&src_conn, &mut dst_conn)
        .context("Failed to initialize SQLite online backup")?;
    backup
        .run_to_completion(100, Duration::from_millis(10), None)
        .context("SQLite online backup failed")?;

    Ok(())
}

/// Restore `dst` from `backup_path` if a purge transaction fails.
pub fn restore_database(backup_path: &Path, dst: &Path) -> Result<()> {
    if backup_path.is_file() {
        fs::copy(backup_path, dst).with_context(|| {
            format!(
                "Failed to restore database from {} to {}",
                backup_path.display(),
                dst.display()
            )
        })?;
        // Remove stale WAL/SHM sidecars so SQLite reads the restored main DB cleanly.
        for suffix in ["-wal", "-shm"] {
            let sidecar = format!("{}{}", dst.display(), suffix);
            let _ = fs::remove_file(sidecar);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DbPurgeStats {
    pub fts_deleted: usize,
    pub parents_deleted: usize,
    pub summaries_deleted: usize,
    pub vacuumed: bool,
}

/// Delete matched rows inside a single transaction and run `VACUUM` so freed SQLite
/// pages containing old strings are physically compacted away.
pub fn purge_database(
    db_path: &Path,
    matched_ids: &BTreeSet<String>,
    fts_rowids: &[i64],
) -> Result<DbPurgeStats> {
    if !db_path.is_file() || (matched_ids.is_empty() && fts_rowids.is_empty()) {
        return Ok(DbPurgeStats::default());
    }

    let mut conn = Connection::open(db_path)
        .with_context(|| format!("Failed to open {} for writing", db_path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;

    let schema = inspect_schema(&conn)?;
    let mut stats = DbPurgeStats::default();

    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        // 1. Delete matched FTS rows by rowid in chunks (stays well under SQLite's variable limit).
        if schema.has_fts && !fts_rowids.is_empty() {
            for chunk in fts_rowids.chunks(500) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!("DELETE FROM conversations_fts WHERE rowid IN ({placeholders})");
                stats.fts_deleted += tx.execute(&sql, params_from_iter(chunk.iter()))?;
            }
        }

        // 2. Delete matched rows from `conversation_parents`.
        if schema.has_parents
            && schema.parents_cols.contains("conversation_id")
            && schema.parents_cols.contains("parent_id")
            && !matched_ids.is_empty()
        {
            let ids: Vec<&String> = matched_ids.iter().collect();
            for chunk in ids.chunks(250) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!(
                    "DELETE FROM conversation_parents WHERE conversation_id IN ({placeholders}) OR parent_id IN ({placeholders})"
                );
                let mut params: Vec<&str> = Vec::with_capacity(chunk.len() * 2);
                for id in chunk {
                    params.push(id.as_str());
                }
                for id in chunk {
                    params.push(id.as_str());
                }
                stats.parents_deleted += tx.execute(&sql, params_from_iter(params))?;
            }
        }

        // 3. Delete matched rows from `conversation_summaries`.
        if schema.has_summaries
            && schema.summaries_cols.contains("conversation_id")
            && !matched_ids.is_empty()
        {
            let ids: Vec<&String> = matched_ids.iter().collect();
            for chunk in ids.chunks(500) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!(
                    "DELETE FROM conversation_summaries WHERE conversation_id IN ({placeholders})"
                );
                stats.summaries_deleted +=
                    tx.execute(&sql, params_from_iter(chunk.iter().map(|s| s.as_str())))?;
            }
        }

        tx.commit()?;
    }

    // Compact database and checkpoint WAL so deleted strings cannot linger in free pages.
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    conn.execute_batch("VACUUM;")
        .context("SQLite VACUUM failed after purging rows")?;
    stats.vacuumed = true;

    Ok(stats)
}
