use assert_cmd::Command;
use predicates::prelude::*;
use rusqlite::Connection;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct TestEnv {
    _root: TempDir,
    home: PathBuf,
    gemini: PathBuf,
    config: PathBuf,
    acme_dir: PathBuf,
    acme_v2_dir: PathBuf,
    other_dir: PathBuf,
    db_path: PathBuf,
    hub_proto: PathBuf,
    proj_cfg_acme: PathBuf,
    proj_cfg_other: PathBuf,
    proj_cfg_multi: PathBuf,
    install_log: PathBuf,
    gemini_md: PathBuf,
    state_vscdb: PathBuf,
    ws_acme: PathBuf,
    ws_acme_v2: PathBuf,
    ws_other: PathBuf,
}

impl TestEnv {
    fn setup() -> Self {
        let root = TempDir::new().unwrap();
        let home = root.path().join("home");
        let gemini = home.join(".gemini");
        let agy = gemini.join("antigravity");
        let config = home.join(".config");
        let projects = home.join("projects");

        let acme_dir = projects.join("acme-prototype");
        let acme_v2_dir = projects.join("acme-prototype-v2");
        let other_dir = projects.join("other-project");

        for d in [
            &acme_dir,
            &acme_v2_dir,
            &other_dir,
            &agy.join("brain"),
            &agy.join("annotations"),
            &agy.join("conversations"),
            &gemini.join("config/projects"),
            &gemini.join("logs"),
        ] {
            fs::create_dir_all(d).unwrap();
        }

        // Populate realistic files inside project directories
        fs::write(acme_dir.join("README.md"), "# Acme Prototype\n").unwrap();
        fs::write(acme_v2_dir.join("README.md"), "# Acme V2\n").unwrap();
        fs::write(other_dir.join("README.md"), "# Other Project\n").unwrap();

        // Create per-conversation artifacts for:
        // - uuid-acme-1 (primary)
        // - uuid-acme-child (subagent linked via conversation_parents, no workspace_uris of its own)
        // - uuid-acme-orphan (only on disk in .pb binary file, missing from SQLite!)
        // - uuid-acme-keyword (only matched when `-k Acme` is passed; workspace_uris empty)
        // - uuid-acme-v2 (sibling with prefix collision — MUST survive!)
        // - uuid-other-1 (unrelated project — MUST survive!)
        let create_artifacts = |uuid: &str, payload: &[u8]| {
            let brain = agy.join("brain").join(uuid);
            fs::create_dir_all(&brain).unwrap();
            fs::write(brain.join("task.md"), payload).unwrap();
            fs::write(
                agy.join("annotations").join(format!("{uuid}.pbtxt")),
                payload,
            )
            .unwrap();
            fs::write(
                agy.join("conversations").join(format!("{uuid}.pb")),
                payload,
            )
            .unwrap();
            fs::write(
                agy.join("conversations").join(format!("{uuid}.db")),
                payload,
            )
            .unwrap();
        };

        let acme_str = acme_dir.to_string_lossy().to_string();
        let acme_v2_str = acme_v2_dir.to_string_lossy().to_string();
        let other_str = other_dir.to_string_lossy().to_string();

        create_artifacts(
            "uuid-acme-1",
            format!("\x0a\x10{acme_str}\x12\x05hello").as_bytes(),
        );
        create_artifacts("uuid-acme-child", b"subagent output without path");
        create_artifacts(
            "uuid-acme-orphan",
            format!("\x0a\x21{acme_str}\x12\x06orphan").as_bytes(),
        );
        create_artifacts("uuid-acme-keyword", b"brand discussion about Acme launch");
        create_artifacts(
            "uuid-acme-v2",
            format!("\x0a\x24{acme_v2_str}\x12\x02v2").as_bytes(),
        );
        create_artifacts(
            "uuid-other-1",
            format!("\x0a\x20{other_str}\x12\x05other").as_bytes(),
        );

        // Create realistic SQLite `conversation_summaries.db` with FTS5 and conversation_parents
        let db_path = agy.join("conversation_summaries.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                preview TEXT,
                workspace_uris TEXT
            );
            CREATE VIRTUAL TABLE conversations_fts USING fts5(
                workspace,
                project,
                user_body,
                agent_body
            );
            CREATE TABLE conversation_parents (
                conversation_id TEXT PRIMARY KEY,
                parent_id TEXT NOT NULL
            );
            ",
        )
        .unwrap();

        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
            (
                "uuid-acme-1",
                "Acme Project Execution Plan",
                format!("Working in {acme_str}"),
                format!("[\"file://{acme_str}\"]"),
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
            (
                "uuid-acme-child",
                "Subagent Research",
                "Researching design tokens",
                "",
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
            (
                "uuid-acme-keyword",
                "Acme Branding Brainstorm",
                "Logo ideas before repo existed",
                "",
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
            (
                "uuid-acme-v2",
                "V2 Architecture",
                format!("Working in {acme_v2_str}"),
                format!("[\"file://{acme_v2_str}\"]"),
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
            (
                "uuid-other-1",
                "Other Backend",
                format!("Working in {other_str}"),
                format!("[\"file://{other_str}\"]"),
            ),
        )
        .unwrap();

        conn.execute(
            "INSERT INTO conversation_parents VALUES (?1, ?2)",
            ("uuid-acme-child", "uuid-acme-1"),
        )
        .unwrap();

        conn.execute(
            "INSERT INTO conversations_fts (workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4)",
            (
                format!("file://{acme_str}"),
                "acme-prototype",
                format!("Inspect {acme_str}/src"),
                "Done",
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts (workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4)",
            (
                "",
                "",
                "Brainstorm Acme pitch deck",
                "Here are some ideas",
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts (workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4)",
            (
                format!("file://{acme_v2_str}"),
                "acme-prototype-v2",
                format!("Build {acme_v2_str}"),
                "Ready",
            ),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversations_fts (workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4)",
            (
                format!("file://{other_str}"),
                "other-project",
                "Train model",
                "Complete",
            ),
        )
        .unwrap();
        drop(conn);

        // Mock `~/.gemini/antigravity/agyhub_summaries_proto.pb` with map entries for acme & other
        let hub_proto = agy.join("agyhub_summaries_proto.pb");
        let mut pb_bytes = Vec::new();
        pb_bytes.extend_from_slice(&encode_pb_map_entry(
            "uuid-acme-1",
            format!("\x0a\x10{acme_str}\x12\x04acme").as_bytes(),
        ));
        pb_bytes.extend_from_slice(&encode_pb_map_entry(
            "uuid-other-1",
            format!("\x0a\x10{other_str}\x12\x05other").as_bytes(),
        ));
        fs::write(&hub_proto, &pb_bytes).unwrap();

        // Mock `~/.gemini/config/projects/<uuid>.json`
        let projects_cfg_dir = gemini.join("config/projects");
        let proj_cfg_acme = projects_cfg_dir.join("proj-acme.json");
        let proj_cfg_other = projects_cfg_dir.join("proj-other.json");
        let proj_cfg_multi = projects_cfg_dir.join("proj-multi.json");
        fs::write(
            &proj_cfg_acme,
            format!(
                r#"{{"id":"proj-acme","name":"acme-prototype","projectResources":{{"resources":[{{"folderUri":"file://{acme_str}"}}]}}}}"#
            ),
        )
        .unwrap();
        fs::write(
            &proj_cfg_other,
            format!(
                r#"{{"id":"proj-other","name":"other-project","projectResources":{{"resources":[{{"folderUri":"file://{other_str}"}}]}}}}"#
            ),
        )
        .unwrap();
        fs::write(
            &proj_cfg_multi,
            format!(
                r#"{{"id":"proj-multi","name":"combined","projectResources":{{"resources":[{{"folderUri":"file://{acme_str}"}},{{"folderUri":"file://{other_str}"}}]}}}}"#
            ),
        )
        .unwrap();

        // Mock `~/.gemini/logs/install.log`
        let install_log = gemini.join("logs").join("install.log");
        fs::write(
            &install_log,
            format!(
                "2026-12-01 agy --add-dir={acme_str}\n\
                 2026-12-02 agy --add-dir={acme_v2_str}\n\
                 2026-12-03 agy --add-dir={other_str}\n"
            ),
        )
        .unwrap();

        // Mock `~/.gemini/GEMINI.md` (advisory only — MUST NOT be modified!)
        let gemini_md = gemini.join("GEMINI.md");
        fs::write(
            &gemini_md,
            format!("# Global Rules\nRemember design choices from {acme_str}\n"),
        )
        .unwrap();

        // Mock `~/.config/Antigravity/User/workspaceStorage/<hash>/workspace.json`
        let ws_root = config.join("Antigravity/User/workspaceStorage");
        let ws_acme = ws_root.join("hash-acme");
        let ws_acme_v2 = ws_root.join("hash-acme-v2");
        let ws_other = ws_root.join("hash-other");
        for (dir, target) in [
            (&ws_acme, &acme_str),
            (&ws_acme_v2, &acme_v2_str),
            (&ws_other, &other_str),
        ] {
            fs::create_dir_all(dir).unwrap();
            fs::write(
                dir.join("workspace.json"),
                format!("{{\"folder\": \"file://{target}\"}}"),
            )
            .unwrap();
        }

        // Mock `~/.config/Antigravity/User/globalStorage/state.vscdb` (advisory only)
        let global_storage = config.join("Antigravity/User/globalStorage");
        fs::create_dir_all(&global_storage).unwrap();
        let state_vscdb = global_storage.join("state.vscdb");
        fs::write(
            &state_vscdb,
            format!("recent: file://{acme_str} and file://{other_str}"),
        )
        .unwrap();

        Self {
            _root: root,
            home,
            gemini,
            config,
            acme_dir,
            acme_v2_dir,
            other_dir,
            db_path,
            hub_proto,
            proj_cfg_acme,
            proj_cfg_other,
            proj_cfg_multi,
            install_log,
            gemini_md,
            state_vscdb,
            ws_acme,
            ws_acme_v2,
            ws_other,
        }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::cargo_bin("agy-purge").unwrap();
        cmd.env("AGY_PURGE_HOME", &self.home)
            .env("AGY_PURGE_GEMINI_DIR", &self.gemini)
            .env("AGY_PURGE_CONFIG_DIR", &self.config)
            .env("NO_COLOR", "1");
        cmd
    }

    fn count_rows(&self, table: &str) -> i64 {
        let conn = Connection::open(&self.db_path).unwrap();
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn backup_files(&self) -> Vec<PathBuf> {
        fs::read_dir(self.gemini.join("antigravity"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains(".db.bak"))
                    .unwrap_or(false)
            })
            .collect()
    }
}

#[test]
fn test_list_discovers_projects() {
    let env = TestEnv::setup();
    let assert = env.cmd().args(["list", "--json"]).assert().success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    let parsed: Vec<Value> = serde_json::from_str(&stdout).unwrap();

    let names: Vec<&str> = parsed
        .iter()
        .filter_map(|v| v.get("name").and_then(|n| n.as_str()))
        .collect();
    assert!(names.contains(&"acme-prototype"));
    assert!(names.contains(&"acme-prototype-v2"));
    assert!(names.contains(&"other-project"));
}

#[test]
fn test_dry_run_makes_no_changes() {
    let env = TestEnv::setup();
    env.cmd()
        .args(["--dry-run", env.acme_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("DRY RUN"))
        .stdout(predicate::str::contains("uuid-acme-1"))
        .stdout(predicate::str::contains("uuid-acme-child"))
        .stdout(predicate::str::contains("uuid-acme-orphan"));

    // Everything must still exist untouched.
    assert!(env.acme_dir.is_dir());
    assert!(env.ws_acme.is_dir());
    assert_eq!(env.count_rows("conversation_summaries"), 5);
    assert_eq!(env.count_rows("conversations_fts"), 4);
    assert_eq!(env.count_rows("conversation_parents"), 1);
    assert!(env.backup_files().is_empty());
}

#[test]
fn test_full_purge_removes_target_and_preserves_siblings() {
    let env = TestEnv::setup();
    let gemini_md_before = fs::read_to_string(&env.gemini_md).unwrap();
    let state_vscdb_before = fs::read(&env.state_vscdb).unwrap();

    env.cmd()
        .args(["--yes", "--force", "acme-prototype"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Purge Complete"))
        .stdout(predicate::str::contains("PASS:"))
        .stdout(predicate::str::contains("GEMINI.md"))
        .stdout(predicate::str::contains("state.vscdb"));

    // 1. Project directory removed; siblings preserved.
    assert!(!env.acme_dir.exists());
    assert!(env.acme_v2_dir.is_dir());
    assert!(env.other_dir.is_dir());

    // 2. Per-conversation artifacts removed for primary, subagent child, and orphan;
    //    siblings & keyword-only conversation untouched.
    let agy = env.gemini.join("antigravity");
    for gone in ["uuid-acme-1", "uuid-acme-child", "uuid-acme-orphan"] {
        assert!(!agy.join("brain").join(gone).exists());
        assert!(!agy
            .join("annotations")
            .join(format!("{gone}.pbtxt"))
            .exists());
        assert!(!agy
            .join("conversations")
            .join(format!("{gone}.pb"))
            .exists());
        assert!(!agy
            .join("conversations")
            .join(format!("{gone}.db"))
            .exists());
    }
    for kept in ["uuid-acme-v2", "uuid-other-1", "uuid-acme-keyword"] {
        assert!(agy.join("brain").join(kept).is_dir());
        assert!(agy
            .join("annotations")
            .join(format!("{kept}.pbtxt"))
            .is_file());
        assert!(agy
            .join("conversations")
            .join(format!("{kept}.pb"))
            .is_file());
    }

    // 3. SQLite rows: 2 removed (uuid-acme-1, uuid-acme-child), 3 remain;
    //    1 parent link removed; 1 FTS row removed, 3 remain.
    assert_eq!(env.count_rows("conversation_summaries"), 3);
    assert_eq!(env.count_rows("conversation_parents"), 0);
    assert_eq!(env.count_rows("conversations_fts"), 3);

    // 4. `workspaceStorage`: acme removed; acme-v2 and other preserved.
    assert!(!env.ws_acme.exists());
    assert!(env.ws_acme_v2.is_dir());
    assert!(env.ws_other.is_dir());

    // 5. `install.log`: acme line scrubbed; sibling lines preserved.
    let log_after = fs::read_to_string(&env.install_log).unwrap();
    assert!(!log_after.contains(&format!("--add-dir={}\n", env.acme_dir.display())));
    assert!(log_after.contains("acme-prototype-v2"));
    assert!(log_after.contains("other-project"));

    // 6. Advisory-only files MUST NOT have been modified.
    assert_eq!(
        fs::read_to_string(&env.gemini_md).unwrap(),
        gemini_md_before
    );
    assert_eq!(fs::read(&env.state_vscdb).unwrap(), state_vscdb_before);

    // 7. `agyhub_summaries_proto.pb` pruned `uuid-acme-1`, preserved `uuid-other-1`.
    let pb_after = fs::read(&env.hub_proto).unwrap();
    assert!(!pb_after
        .windows(b"uuid-acme-1".len())
        .any(|w| w == b"uuid-acme-1"));
    assert!(pb_after
        .windows(b"uuid-other-1".len())
        .any(|w| w == b"uuid-other-1"));

    // 8. Project registry configs: single-folder deleted, unrelated preserved, multi-folder trimmed.
    assert!(!env.proj_cfg_acme.exists());
    assert!(env.proj_cfg_other.is_file());
    assert!(env.proj_cfg_multi.is_file());
    let multi_json: Value =
        serde_json::from_str(&fs::read_to_string(&env.proj_cfg_multi).unwrap()).unwrap();
    let remaining_resources = multi_json["projectResources"]["resources"]
        .as_array()
        .unwrap();
    assert_eq!(remaining_resources.len(), 1);
    assert!(remaining_resources[0]["folderUri"]
        .as_str()
        .unwrap()
        .contains("other-project"));

    // 9. Temporary SQLite backup was auto-removed after passing verification audit.
    assert!(env.backup_files().is_empty());
}

#[test]
fn test_keep_dir_preserves_project_folder() {
    let env = TestEnv::setup();
    env.cmd()
        .args([
            "--yes",
            "--force",
            "--keep-dir",
            env.acme_dir.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert!(env.acme_dir.is_dir());
    assert!(env.acme_dir.join("README.md").is_file());
    assert!(!env.ws_acme.exists());
    assert_eq!(env.count_rows("conversation_summaries"), 3);
}

#[test]
fn test_keyword_flag_matches_title_only_conversations() {
    let env = TestEnv::setup();
    env.cmd()
        .args([
            "--yes",
            "--force",
            "-k",
            "Acme",
            env.acme_dir.to_str().unwrap(),
        ])
        .assert()
        .success();

    // Now `uuid-acme-keyword` and its FTS row should ALSO be purged!
    let agy = env.gemini.join("antigravity");
    assert!(!agy.join("brain").join("uuid-acme-keyword").exists());
    assert_eq!(env.count_rows("conversation_summaries"), 2);
    assert_eq!(env.count_rows("conversations_fts"), 2);

    // Sibling projects still intact, INCLUDING `acme-prototype-v2`'s line in `install.log`!
    assert!(env.acme_v2_dir.is_dir());
    assert!(env.other_dir.is_dir());
    let log_after = fs::read_to_string(&env.install_log).unwrap();
    assert!(log_after.contains("acme-prototype-v2"));
    assert!(log_after.contains("other-project"));
}

#[test]
fn test_keep_backup_retains_db_backup() {
    let env = TestEnv::setup();
    env.cmd()
        .args([
            "--yes",
            "--force",
            "--keep-backup",
            env.acme_dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("SQLite backup retained"));

    let backups = env.backup_files();
    assert_eq!(backups.len(), 1);
    // Verify the retained backup is a valid SQLite DB with all original 5 rows!
    let conn = Connection::open(&backups[0]).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM conversation_summaries", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(count, 5);
}

#[test]
fn test_safety_refuses_home_and_root() {
    let env = TestEnv::setup();

    env.cmd()
        .args(["--yes", "--force", env.home.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Refusing to delete"));

    env.cmd()
        .args(["--yes", "--force", "/"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Refusing to delete"));

    env.cmd()
        .args(["--yes", "--force", env.gemini.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Refusing to delete"));

    assert!(Path::new(&env.home).is_dir());
    assert!(Path::new(&env.gemini).is_dir());
}

#[test]
fn test_other_workspace_mentioning_target_path_is_never_purged() {
    let env = TestEnv::setup();
    let agy = env.gemini.join("antigravity");

    // Simulate another workspace (`other-project`) whose conversation transcript and FTS
    // body happen to mention the full path of `acme-prototype`.
    let acme_str = env.acme_dir.to_string_lossy().to_string();
    fs::write(
        agy.join("brain/uuid-other-1/transcript.jsonl"),
        format!("Compared layout with {acme_str} earlier\n"),
    )
    .unwrap();
    let conn = Connection::open(&env.db_path).unwrap();
    conn.execute(
        "UPDATE conversations_fts SET user_body = ?1 WHERE project = 'other-project'",
        [format!("Compare against {acme_str} notes")],
    )
    .unwrap();
    drop(conn);

    // Also include the target path inside `uuid-other-1`'s entry in `agyhub_summaries_proto.pb`.
    let mut pb_bytes = Vec::new();
    pb_bytes.extend_from_slice(&encode_pb_map_entry(
        "uuid-acme-1",
        format!("\x0a\x10{acme_str}\x12\x04acme").as_bytes(),
    ));
    pb_bytes.extend_from_slice(&encode_pb_map_entry(
        "uuid-other-1",
        format!("\x0a\x10{acme_str}\x12\x09mentioned").as_bytes(),
    ));
    fs::write(&env.hub_proto, &pb_bytes).unwrap();

    env.cmd()
        .args(["--yes", "--force", env.acme_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("PASS:"));

    // `uuid-other-1` artifacts, DB/FTS rows, and hub proto entry MUST remain completely intact!
    assert!(agy.join("brain/uuid-other-1/transcript.jsonl").is_file());
    assert!(agy.join("conversations/uuid-other-1.pb").is_file());
    assert_eq!(env.count_rows("conversation_summaries"), 3);
    assert_eq!(env.count_rows("conversations_fts"), 3);
    let pb_after = fs::read(&env.hub_proto).unwrap();
    assert!(!pb_after
        .windows(b"uuid-acme-1".len())
        .any(|w| w == b"uuid-acme-1"));
    assert!(pb_after
        .windows(b"uuid-other-1".len())
        .any(|w| w == b"uuid-other-1"));
}

#[test]
fn test_same_basename_different_parent_dir_is_completely_isolated() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("home");
    let gemini = home.join(".gemini");
    let agy = gemini.join("antigravity");
    let config = home.join(".config");

    let proj_copy = home.join("projects").join("same-name-project");
    let work_copy = home.join("work").join("same-name-project");

    for d in [
        &proj_copy,
        &work_copy,
        &agy.join("brain"),
        &agy.join("annotations"),
        &agy.join("conversations"),
        &gemini.join("config/projects"),
        &gemini.join("logs"),
    ] {
        fs::create_dir_all(d).unwrap();
    }

    fs::write(proj_copy.join("file.txt"), "projects copy").unwrap();
    fs::write(work_copy.join("file.txt"), "work copy").unwrap();

    let proj_str = proj_copy.to_string_lossy().to_string();
    let work_str = work_copy.to_string_lossy().to_string();

    for (uuid, path_s) in [("uuid-proj", &proj_str), ("uuid-work", &work_str)] {
        let brain = agy.join("brain").join(uuid);
        fs::create_dir_all(&brain).unwrap();
        fs::write(brain.join("task.md"), format!("dir={path_s}")).unwrap();
        fs::write(
            agy.join("annotations").join(format!("{uuid}.pbtxt")),
            path_s,
        )
        .unwrap();
        fs::write(
            agy.join("conversations").join(format!("{uuid}.pb")),
            format!("\x0a\x10{path_s}\x12\x02ok"),
        )
        .unwrap();
    }

    // Real-schema `conversation_summaries.db` with `conversation_id`, `workspace`, and `project`
    // where BOTH rows have `project = 'same-name-project'`!
    let db_path = agy.join("conversation_summaries.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE conversation_summaries (
            conversation_id TEXT PRIMARY KEY,
            title TEXT,
            preview TEXT,
            workspace_uris TEXT
        );
        CREATE VIRTUAL TABLE conversations_fts USING fts5(
            conversation_id UNINDEXED,
            workspace,
            project,
            user_body,
            agent_body
        );
        CREATE TABLE conversation_parents (
            conversation_id TEXT PRIMARY KEY,
            parent_id TEXT NOT NULL
        );
        ",
    )
    .unwrap();

    conn.execute(
        "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
        (
            "uuid-proj",
            "Projects Session",
            format!("In {proj_str}"),
            format!("[\"file://{proj_str}\"]"),
        ),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
        (
            "uuid-work",
            "Work Session",
            format!("In {work_str}"),
            format!("[\"file://{work_str}\"]"),
        ),
    )
    .unwrap();

    // FTS rows with identical `project = 'same-name-project'` (including one legacy/no-id row
    // differentiated only by `workspace` URI!).
    conn.execute(
        "INSERT INTO conversations_fts (conversation_id, workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4, ?5)",
        ("uuid-proj", format!("file://{proj_str}"), "same-name-project", "hello", "world"),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversations_fts (conversation_id, workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4, ?5)",
        ("uuid-work", format!("file://{work_str}"), "same-name-project", "keep", "me"),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversations_fts (conversation_id, workspace, project, user_body, agent_body) VALUES (?1, ?2, ?3, ?4, ?5)",
        ("", format!("file://{work_str}"), "same-name-project", "orphan work fts", "keep"),
    )
    .unwrap();
    drop(conn);

    // Hub protobuf cache with both entries
    let hub_proto = agy.join("agyhub_summaries_proto.pb");
    let mut pb_bytes = Vec::new();
    pb_bytes.extend_from_slice(&encode_pb_map_entry(
        "uuid-proj",
        format!("\x0a\x10{proj_str}\x12\x04proj").as_bytes(),
    ));
    pb_bytes.extend_from_slice(&encode_pb_map_entry(
        "uuid-work",
        format!("\x0a\x10{work_str}\x12\x04work").as_bytes(),
    ));
    fs::write(&hub_proto, &pb_bytes).unwrap();

    // Both `~/.gemini/config/projects/*.json` have `"name": "same-name-project"`!
    let cfg_proj = gemini.join("config/projects/id-proj.json");
    let cfg_work = gemini.join("config/projects/id-work.json");
    fs::write(
        &cfg_proj,
        format!(
            r#"{{"id":"id-proj","name":"same-name-project","projectResources":{{"resources":[{{"folderUri":"file://{proj_str}"}}]}}}}"#
        ),
    )
    .unwrap();
    fs::write(
        &cfg_work,
        format!(
            r#"{{"id":"id-work","name":"same-name-project","projectResources":{{"resources":[{{"folderUri":"file://{work_str}"}}]}}}}"#
        ),
    )
    .unwrap();

    // Both `workspaceStorage` folders
    let ws_proj = config.join("Antigravity/User/workspaceStorage/hash-proj");
    let ws_work = config.join("Antigravity/User/workspaceStorage/hash-work");
    for (dir, s) in [(&ws_proj, &proj_str), (&ws_work, &work_str)] {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("workspace.json"),
            format!("{{\"folder\":\"file://{s}\"}}"),
        )
        .unwrap();
    }

    // Logs
    let install_log = gemini.join("logs/install.log");
    fs::write(
        &install_log,
        format!("agy --add-dir={proj_str}\nagy --add-dir={work_str}\n"),
    )
    .unwrap();

    // `GEMINI.md` references ONLY the `/work/same-name-project` path — should NOT trigger a
    // false advisory warning when purging `/projects/same-name-project`!
    fs::write(
        gemini.join("GEMINI.md"),
        format!("# Global\nWork rules for {work_str}\n"),
    )
    .unwrap();

    let run_cmd = || {
        let mut c = Command::cargo_bin("agy-purge").unwrap();
        c.env("AGY_PURGE_HOME", &home)
            .env("AGY_PURGE_GEMINI_DIR", &gemini)
            .env("AGY_PURGE_CONFIG_DIR", &config)
            .env("NO_COLOR", "1");
        c
    };

    // 1. Bare ambiguous name MUST fail and list both full paths.
    run_cmd()
        .args(["--dry-run", "same-name-project"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Ambiguous project name"))
        .stderr(predicate::str::contains(&proj_str))
        .stderr(predicate::str::contains(&work_str));

    // 2. Dry-run JSON on `/projects/same-name-project` flags `has_same_name_sibling: true`
    //    and has zero false `GEMINI.md` warnings.
    let dry_out = run_cmd()
        .args(["--dry-run", "--json", &proj_str])
        .assert()
        .success();
    let dry_json: Value = serde_json::from_slice(&dry_out.get_output().stdout).unwrap();
    assert_eq!(dry_json["plan"]["has_same_name_sibling"], Value::Bool(true));
    assert!(dry_json["plan"]["advisory_warnings"]
        .as_array()
        .unwrap()
        .is_empty());

    // 3. Purge `/projects/same-name-project` and verify `/work/same-name-project` is 100% untouched.
    run_cmd()
        .args(["--yes", "--force", &proj_str])
        .assert()
        .success()
        .stdout(predicate::str::contains("PASS:"));

    assert!(!proj_copy.exists());
    assert!(work_copy.is_dir());
    assert!(work_copy.join("file.txt").is_file());

    assert!(!agy.join("brain/uuid-proj").exists());
    assert!(agy.join("brain/uuid-work").is_dir());
    assert!(agy.join("annotations/uuid-work.pbtxt").is_file());
    assert!(agy.join("conversations/uuid-work.pb").is_file());

    let conn = Connection::open(&db_path).unwrap();
    let sum_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM conversation_summaries", [], |r| {
            r.get(0)
        })
        .unwrap();
    let fts_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM conversations_fts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sum_count, 1);
    assert_eq!(fts_count, 2); // Both `uuid-work` and the orphan `/work/` FTS row survived!

    let pb_after = fs::read(&hub_proto).unwrap();
    assert!(!pb_after
        .windows(b"uuid-proj".len())
        .any(|w| w == b"uuid-proj"));
    assert!(pb_after
        .windows(b"uuid-work".len())
        .any(|w| w == b"uuid-work"));

    assert!(!cfg_proj.exists());
    assert!(cfg_work.is_file());

    assert!(!ws_proj.exists());
    assert!(ws_work.is_dir());

    let log_after = fs::read_to_string(&install_log).unwrap();
    assert!(!log_after.contains(&proj_str));
    assert!(log_after.contains(&work_str));
}

#[test]
fn test_other_workspace_subagent_is_protected_from_keyword_and_orphan_sweep() {
    let env = TestEnv::setup();
    let agy = env.gemini.join("antigravity");
    let acme_str = env.acme_dir.to_string_lossy().to_string();

    // Create a subagent child (`uuid-other-child`) of `uuid-other-1` with EMPTY `workspace_uris`
    // whose title mentions `Acme` AND whose disk artifacts mention `acme-prototype`'s full path!
    let brain = agy.join("brain/uuid-other-child");
    fs::create_dir_all(&brain).unwrap();
    fs::write(
        brain.join("transcript.jsonl"),
        format!("Subagent inspected {acme_str}/README.md\n"),
    )
    .unwrap();
    fs::write(
        agy.join("conversations/uuid-other-child.pb"),
        format!("\x0a\x10{acme_str}\x12\x05child"),
    )
    .unwrap();

    let conn = Connection::open(&env.db_path).unwrap();
    conn.execute(
        "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4)",
        (
            "uuid-other-child",
            "Acme Comparison Subagent",
            format!("Read {acme_str}"),
            "",
        ),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_parents VALUES (?1, ?2)",
        ("uuid-other-child", "uuid-other-1"),
    )
    .unwrap();
    drop(conn);

    env.cmd()
        .args([
            "--yes",
            "--force",
            "-k",
            "Acme",
            env.acme_dir.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("PASS:"));

    // `uuid-other-child` inherited ownership from `uuid-other-1` and MUST survive!
    assert!(brain.join("transcript.jsonl").is_file());
    assert!(agy.join("conversations/uuid-other-child.pb").is_file());
    let conn = Connection::open(&env.db_path).unwrap();
    let still_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM conversation_summaries WHERE conversation_id = 'uuid-other-child'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(still_exists, 1);
}

#[test]
fn test_orphan_on_disk_also_cleans_leftover_fts_parents_and_subagents() {
    let env = TestEnv::setup();
    let agy = env.gemini.join("antigravity");

    // Simulate a partially UI-deleted conversation: `uuid-acme-orphan` is ONLY on disk (no row
    // in `conversation_summaries`), but still has a leftover FTS chunk (keyed by `conversation_id`)
    // AND a `conversation_parents` link to `uuid-orphan-subagent`!
    let sub_brain = agy.join("brain/uuid-orphan-subagent");
    fs::create_dir_all(&sub_brain).unwrap();
    fs::write(sub_brain.join("task.md"), "subagent without path").unwrap();

    let conn = Connection::open(&env.db_path).unwrap();
    conn.execute_batch(
        "
        DROP TABLE conversations_fts;
        CREATE VIRTUAL TABLE conversations_fts USING fts5(
            conversation_id UNINDEXED,
            workspace,
            project,
            user_body,
            agent_body
        );
        ",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversations_fts VALUES ('uuid-acme-orphan', '', '', 'leftover chunk without path', 'reply')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversations_fts VALUES ('uuid-other-1', '', '', 'keep other chunk', 'reply')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO conversation_parents VALUES ('uuid-orphan-subagent', 'uuid-acme-orphan')",
        [],
    )
    .unwrap();
    drop(conn);

    env.cmd()
        .args(["--yes", "--force", env.acme_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("PASS:"));

    assert!(!sub_brain.exists());
    assert_eq!(env.count_rows("conversation_parents"), 0);
    assert_eq!(env.count_rows("conversations_fts"), 1);
}

#[test]
fn test_64kib_chunk_boundary_prefix_collision_is_not_swept() {
    let env = TestEnv::setup();
    let agy = env.gemini.join("antigravity");
    let acme_bytes = env.acme_dir.to_string_lossy().as_bytes().to_vec();

    // Place `.../acme-prototype` so its last byte lands at exact index `65536 - 1` (end of the
    // first 64 KiB read chunk) and `-v2` begins at byte `65536`!
    let chunk_size = 64 * 1024;
    let pad_len = chunk_size - acme_bytes.len();
    let mut payload = vec![b' '; pad_len];
    payload.extend_from_slice(&acme_bytes);
    payload.extend_from_slice(b"-v2 trailing data");
    assert_eq!(&payload[pad_len..chunk_size], acme_bytes.as_slice());
    assert_eq!(&payload[chunk_size..chunk_size + 3], b"-v2");

    let edge_pb = agy.join("conversations/uuid-chunk-edge.pb");
    fs::write(&edge_pb, &payload).unwrap();

    env.cmd()
        .args(["--yes", "--force", env.acme_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("PASS:"));

    // Must NOT have been falsely swept!
    assert!(edge_pb.is_file());
}

#[test]
fn test_whitespace_keyword_is_ignored() {
    let env = TestEnv::setup();
    fs::write(
        &env.gemini_md,
        "# Global Rules\n   Indented unrelated rule\n",
    )
    .unwrap();

    let out = env
        .cmd()
        .args([
            "--dry-run",
            "--json",
            "-k",
            "   ",
            env.acme_dir.to_str().unwrap(),
        ])
        .assert()
        .success();

    let parsed: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let warnings = parsed["plan"]["advisory_warnings"].as_array().unwrap();
    assert!(
        !warnings
            .iter()
            .any(|w| w["path"].as_str().unwrap().ends_with("GEMINI.md")),
        "Whitespace-only keyword should never match GEMINI.md"
    );
}

fn encode_pb_map_entry(uuid: &str, value_payload: &[u8]) -> Vec<u8> {
    fn write_varint(buf: &mut Vec<u8>, mut v: u64) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                buf.push(byte);
                break;
            } else {
                buf.push(byte | 0x80);
            }
        }
    }
    let mut entry = Vec::new();
    entry.push(0x0a);
    write_varint(&mut entry, uuid.len() as u64);
    entry.extend_from_slice(uuid.as_bytes());
    entry.push(0x12);
    write_varint(&mut entry, value_payload.len() as u64);
    entry.extend_from_slice(value_payload);

    let mut outer = Vec::new();
    outer.push(0x0a);
    write_varint(&mut outer, entry.len() as u64);
    outer.extend_from_slice(&entry);
    outer
}
