use super::*;

#[test]
fn interrupted_effect_survives_reopen_and_must_be_reviewed() {
    let dir = temp_workspace("reopen");
    let db = dir.0.join("tasks.db");
    let workspace = dir.0.join("work");
    std::fs::create_dir(&workspace).unwrap();
    let scope = workspace.to_string_lossy().into_owned();
    let conn = Connection::open(&db).unwrap();
    init(&conn).unwrap();
    start(
        &conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "Fix the example",
        &scope,
        &[],
    )
    .unwrap();
    assert!(start(
        &conn,
        &TaskRequest::new("s", "other"),
        "r2",
        "other",
        &scope,
        &[]
    )
    .is_err());
    let completed = begin_action(&conn, "t", "r1", "write_file", "first", &[], false).unwrap();
    finish_action(&conn, "t", "r1", completed, Some(true), None, None).unwrap();
    begin_action(&conn, "t", "r1", "write_file", "second", &[], false).unwrap();
    drop(conn);
    let conn = Connection::open(&db).unwrap();
    init(&conn).unwrap();
    recover(&conn).unwrap();
    let view = load(&conn, "s").unwrap().unwrap();
    assert_eq!(view.reason.as_deref(), Some("app_interrupted"));
    assert_eq!(
        view.actions
            .iter()
            .map(|a| a.status.as_str())
            .collect::<Vec<_>>(),
        ["done", "uncertain"]
    );
    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r3", "", &scope, &[]).unwrap();
    assert!(resumed.needs_review);
    assert!(begin_action(&conn, "t", "r3", "write_file", "guarded", &[], false).is_err());
    approve_review(&conn, "t", "r3").unwrap();
    begin_action(&conn, "t", "r3", "write_file", "fresh", &[], false).unwrap();
    assert_eq!(load(&conn, "s").unwrap().unwrap().actions.len(), 3);
}

#[test]
fn verification_uses_exit_status_and_is_invalidated_by_an_edit() {
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(&conn, &TaskRequest::new("s", "t"), "r", "goal", "", &[]).unwrap();
    for (code, expected) in [(1, "failed"), (0, "passed")] {
        let id = begin_action(&conn, "t", "r", "run_command", "check", &[], true).unwrap();
        finish_action(&conn, "t", "r", id, Some(code == 0), Some(code), None).unwrap();
        assert_eq!(
            load(&conn, "s").unwrap().unwrap().verification.status,
            expected
        );
    }
    begin_action(&conn, "t", "r", "edit_file", "edit", &[], false).unwrap();
    assert_eq!(
        load(&conn, "s").unwrap().unwrap().verification.status,
        "stale"
    );
}

#[test]
fn failed_intent_transaction_preserves_previous_evidence() {
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(&conn, &TaskRequest::new("s", "t"), "r", "goal", "", &[]).unwrap();
    let id = begin_action(&conn, "t", "r", "run_command", "check", &[], true).unwrap();
    finish_action(&conn, "t", "r", id, Some(true), Some(0), None).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_action BEFORE INSERT ON agent_task_actions BEGIN SELECT RAISE(ABORT, 'disk failure'); END;").unwrap();
    assert!(begin_action(&conn, "t", "r", "write_file", "edit", &[], false).is_err());
    assert_eq!(
        load(&conn, "s").unwrap().unwrap().verification.status,
        "passed"
    );
}

struct TempWorkspace(std::path::PathBuf);
impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let target = self.0.canonicalize();
        let temp = std::env::temp_dir().canonicalize();
        if let (Ok(target), Ok(temp)) = (target, temp) {
            if target.parent() == Some(temp.as_path())
                && target
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("aw-agent-task-"))
            {
                let _ = std::fs::remove_dir_all(target);
            }
        }
    }
}

fn temp_workspace(label: &str) -> TempWorkspace {
    let path = std::env::temp_dir().join(format!(
        "aw-agent-task-{label}-{}-{}",
        std::process::id(),
        now()
    ));
    std::fs::create_dir(&path).unwrap();
    TempWorkspace(path)
}

#[test]
fn changed_branch_requires_review_even_at_the_same_commit() {
    let dir = temp_workspace("branch");
    let root = dir.0.to_string_lossy();
    for args in [
        &["init", "-b", "original"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ][..],
    ] {
        crate::git_commands::git_stdout(&root, args).unwrap();
    }
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(&conn, &TaskRequest::new("s", "t"), "r1", "goal", &root, &[]).unwrap();
    conn.execute(
        "UPDATE agent_tasks SET status = 'waiting_approval' WHERE task_id = 't'",
        [],
    )
    .unwrap();
    recover(&conn).unwrap();
    crate::git_commands::git_stdout(&root, &["switch", "-c", "same-commit"]).unwrap();
    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r2", "", "", &[]).unwrap();
    assert_eq!(resumed.branch.as_deref(), Some("same-commit"));
    assert!(resumed.needs_review);
    assert!(resumed.actions.is_empty());
    assert!(start(&conn, &TaskRequest::resume("s", "t"), "r3", "", "", &[]).is_err());
    std::fs::write(dir.0.join("elsewhere.txt"), "changed since review started").unwrap();
    assert!(approve_review(&conn, "t", "r2")
        .unwrap_err()
        .to_string()
        .contains("TASK_WORKSPACE_CHANGED_DURING_REVIEW"));
    assert!(begin_action(&conn, "t", "r2", "write_file", "guarded", &[], false).is_err());
}

#[test]
fn a_write_ignored_by_git_still_invalidates_a_recorded_path() {
    let dir = temp_workspace("paths");
    let root = dir.0.to_string_lossy();
    crate::git_commands::git_stdout(&root, &["init"]).unwrap();
    std::fs::write(dir.0.join(".gitignore"), "ignored.txt\n").unwrap();
    let file = dir.0.join("ignored.txt");
    std::fs::write(&file, b"old").unwrap();
    let paths = vec![file.to_string_lossy().into_owned()];
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(&conn, &TaskRequest::new("s", "t"), "r1", "goal", &root, &[]).unwrap();
    let action = begin_action(&conn, "t", "r1", "write_file", "file", &paths, false).unwrap();
    finish_action(&conn, "t", "r1", action, Some(true), None, None).unwrap();
    let action = begin_action(&conn, "t", "r1", "run_command", "check", &[], true).unwrap();
    finish_action(&conn, "t", "r1", action, Some(true), Some(0), None).unwrap();
    let mut evidence = current_verification(&conn, "t").unwrap();
    std::fs::write(&file, b"new").unwrap();
    let current = WorkspaceState::capture(&root, &[], paths);
    stale_if_changed(&mut evidence, &current);
    assert_eq!(evidence.status, "stale");
}

#[test]
fn failed_result_transaction_leaves_the_action_uncertain_after_recovery() {
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(&conn, &TaskRequest::new("s", "t"), "r1", "goal", "", &[]).unwrap();
    let action = begin_action(&conn, "t", "r1", "write_file", "file", &[], false).unwrap();
    conn.execute_batch("CREATE TRIGGER fail_result BEFORE UPDATE ON agent_task_actions BEGIN SELECT RAISE(ABORT, 'disk failure'); END;").unwrap();
    assert!(finish_action(&conn, "t", "r1", action, Some(true), None, None).is_err());
    conn.execute_batch("DROP TRIGGER fail_result;").unwrap();
    recover(&conn).unwrap();
    let previous = load(&conn, "s").unwrap().unwrap();
    assert!(previous.needs_review);
    assert_eq!(previous.actions[0].status, "uncertain");
}

fn record_check(conn: &Connection, request: &str, code: i32) {
    let check = begin_action(
        conn,
        "t",
        request,
        "run_command",
        "fixture check",
        &[],
        true,
    )
    .unwrap();
    let detail = (code != 0).then_some("Expected fixture text is missing");
    finish_action(
        conn,
        "t",
        request,
        check,
        Some(code == 0),
        Some(code),
        detail,
    )
    .unwrap();
}

#[test]
fn resume_repairs_only_legacy_empty_commands() {
    let dir = temp_workspace("legacy-empty-command");
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &dir.0.to_string_lossy());
    let record = |name, summary, paths: &[String], detail| {
        let id = begin_action(&conn, "t", "r1", name, summary, paths, false).unwrap();
        finish_action(&conn, "t", "r1", id, None, None, Some(detail)).unwrap();
    };
    record("run_command", "", &[], "命令为空");
    record("run_command", "git push", &[], "命令超过 60 秒，已停止");
    record("start_process", "", &[], "命令为空");
    record("run_command", "", &[dir.0.join("file").to_string_lossy().into_owned()], "命令为空");
    record("run_command", "", &[], "other error");
    record_check(&conn, "r1", 0);
    finish_task(&conn, "t", "r1", "completed").unwrap();
    let interrupted = load(&conn, "s").unwrap().unwrap();
    assert_eq!(interrupted.reason.as_deref(), Some("review_required"));
    assert!(interrupted.needs_review);
    assert_eq!(interrupted.verification.status, "passed");

    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r2", "", "", &[]).unwrap();
    assert_eq!(resumed.actions[1].status, "failed");
    assert!(resumed.actions[2..6].iter().all(|action| action.status == "uncertain"));
    assert!(resumed.needs_review);
    assert_eq!(resumed.verification.status, "passed");
}

fn waiting_for_review(conn: &Connection, workspace: &str, verification_code: i32) {
    changed_task(conn, workspace);
    let action = begin_action(conn, "t", "r1", "run_command", "existing action", &[], false).unwrap();
    finish_action(conn, "t", "r1", action, None, None, Some("outcome unknown")).unwrap();
    record_check(conn, "r1", verification_code);
    finish_task(conn, "t", "r1", "completed").unwrap();
    let resumed = start(conn, &TaskRequest::resume("s", "t"), "r2", "", "", &[]).unwrap();
    assert!(resumed.needs_review);
    conn.execute("UPDATE agent_tasks SET status = 'waiting_approval' WHERE task_id = 't'", []).unwrap();
}

#[test]
fn review_confirmation_checks_the_workspace_again() {
    let dir = temp_workspace("review-changed");
    let conn = Connection::open_in_memory().unwrap();
    waiting_for_review(&conn, &dir.0.to_string_lossy(), 0);
    std::fs::write(dir.0.join("external.txt"), "changed during confirmation").unwrap();

    let (outcome, view) = complete_review(&conn, "t", "r2", "completed").unwrap();
    assert_eq!(outcome, ReviewCompletion::WorkspaceChanged);
    assert_eq!(view.status, "interrupted");
    assert_eq!(view.reason.as_deref(), Some("review_workspace_changed"));
    assert!(view.needs_review);
    assert_eq!(view.actions[1].status, "uncertain");
    assert_eq!(view.verification.status, "stale");
}

#[test]
fn review_confirmation_saves_review_and_terminal_state_together() {
    let dir = temp_workspace("review-atomic");
    let conn = Connection::open_in_memory().unwrap();
    waiting_for_review(&conn, &dir.0.to_string_lossy(), 0);
    conn.execute_batch(
        "CREATE TRIGGER fail_end BEFORE UPDATE OF status ON agent_tasks WHEN NEW.status = 'ended'
         BEGIN SELECT RAISE(ABORT, 'disk failure'); END;",
    ).unwrap();
    assert!(complete_review(&conn, "t", "r2", "completed").is_err());
    let unchanged = load(&conn, "s").unwrap().unwrap();
    assert_eq!(unchanged.status, "waiting_approval");
    assert!(unchanged.needs_review);
    assert_eq!(unchanged.actions[1].status, "uncertain");

    conn.execute_batch("DROP TRIGGER fail_end").unwrap();
    let (outcome, view) = complete_review(&conn, "t", "r2", "completed").unwrap();
    assert_eq!(outcome, ReviewCompletion::Completed);
    assert_eq!(view.status, "ended");
    assert!(!view.needs_review);
    assert_eq!(view.actions[1].status, "reviewed");
    assert_eq!(view.verification.status, "passed");
}

#[test]
fn review_confirmation_does_not_override_failed_verification() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("review-failed-verification");
    let conn = Connection::open_in_memory().unwrap();
    waiting_for_review(&conn, &dir.0.to_string_lossy(), 7);

    let (outcome, view) = complete_review(&conn, "t", "r2", "completed").unwrap();
    assert_eq!(outcome, ReviewCompletion::VerificationRequired("failed".into()));
    assert_eq!(view.status, "interrupted");
    assert_eq!(view.reason.as_deref(), Some("verification_failed"));
    assert!(!view.needs_review);
    assert_eq!(view.actions[1].status, "reviewed");
    assert_eq!(view.verification.exit_code, Some(7));

    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r3", "", "", &[]).unwrap();
    assert!(!resumed.needs_review);
    let (completion, view) = complete_candidate(&conn, "t", "r3", 0, true, "completed").unwrap();
    assert!(!completion.evidence.mutated);
    assert_eq!(completion.decision, GateDecision::Nudge { repair: true });
    assert_eq!(view.status, "running");
    record_check(&conn, "r3", 0);
    let (completion, view) = complete_candidate(&conn, "t", "r3", 1, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Pass);
    assert_eq!(view.status, "ended");
}

#[test]
fn a_workspace_change_before_resume_still_needs_verification_after_plan_approval() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("review-before-resume");
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &dir.0.to_string_lossy());
    recover(&conn).unwrap();
    std::fs::write(dir.0.join("external.txt"), "edited before resume").unwrap();

    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r2", "", "", &[]).unwrap();
    assert!(resumed.needs_review);
    approve_review(&conn, "t", "r2").unwrap();
    record_check(&conn, "r2", 7);
    let (completion, view) = complete_candidate(&conn, "t", "r2", 0, true, "completed").unwrap();
    assert!(!completion.evidence.mutated);
    assert_eq!(completion.decision, GateDecision::Nudge { repair: true });
    assert_eq!(view.status, "running");
}

#[test]
fn review_confirmation_distinguishes_interruption_from_completion() {
    let dir = temp_workspace("review-tools-unavailable");
    let conn = Connection::open_in_memory().unwrap();
    waiting_for_review(&conn, &dir.0.to_string_lossy(), 0);

    let (outcome, view) = complete_review(&conn, "t", "r2", "tools_unavailable").unwrap();
    assert_eq!(outcome, ReviewCompletion::Interrupted("tools_unavailable".into()));
    assert_eq!(view.status, "interrupted");
    assert_eq!(view.reason.as_deref(), Some("tools_unavailable"));
    assert!(!view.needs_review);
}

fn changed_task(conn: &Connection, workspace: &str) {
    init(conn).unwrap();
    start(
        conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "goal",
        workspace,
        &[],
    )
    .unwrap();
    std::fs::write(
        std::path::Path::new(workspace).join("task-change.txt"),
        "changed by task",
    )
    .unwrap();
    let edit = begin_action(conn, "t", "r1", "edit_file", "edit fixture", &[], false).unwrap();
    finish_action(conn, "t", "r1", edit, Some(true), None, None).unwrap();
}

#[test]
fn attempted_actions_without_a_workspace_change_do_not_require_verification() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("attempt-only");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(
        &conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "investigate without changing files",
        &root,
        &[],
    )
    .unwrap();
    let write = begin_action(&conn, "t", "r1", "write_file", "failed write", &[], false).unwrap();
    finish_action(
        &conn,
        "t",
        "r1",
        write,
        Some(false),
        None,
        Some("write failed"),
    )
    .unwrap();
    record_check(&conn, "r1", 7);

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Pass);
    assert!(!completion.evidence.mutated);
    assert_eq!(view.status, "ended");
}

#[test]
fn a_failed_write_to_a_recorded_path_without_a_change_does_not_require_verification() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("failed-path");
    let root = dir.0.to_string_lossy();
    let file = dir.0.join("untouched.txt");
    std::fs::write(&file, b"before").unwrap();
    let paths = vec![file.to_string_lossy().into_owned()];
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(
        &conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "investigate without changing files",
        &root,
        &[],
    )
    .unwrap();
    let write = begin_action(
        &conn,
        "t",
        "r1",
        "write_file",
        "failed write",
        &paths,
        false,
    )
    .unwrap();
    finish_action(
        &conn,
        "t",
        "r1",
        write,
        Some(false),
        None,
        Some("write failed"),
    )
    .unwrap();
    record_check(&conn, "r1", 7);

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Pass);
    assert!(!completion.evidence.mutated);
    assert_eq!(view.status, "ended");
}

#[test]
fn a_changed_git_ignored_path_requires_verification() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("ignored-change");
    let root = dir.0.to_string_lossy();
    crate::git_commands::git_stdout(&root, &["init"]).unwrap();
    std::fs::write(dir.0.join(".gitignore"), "ignored.txt\n").unwrap();
    let file = dir.0.join("ignored.txt");
    std::fs::write(&file, b"old").unwrap();
    let paths = vec![file.to_string_lossy().into_owned()];
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(
        &conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "change an ignored file",
        &root,
        &[],
    )
    .unwrap();
    let write = begin_action(
        &conn,
        "t",
        "r1",
        "write_file",
        "ignored write",
        &paths,
        false,
    )
    .unwrap();
    std::fs::write(&file, b"new").unwrap();
    finish_action(&conn, "t", "r1", write, Some(true), None, None).unwrap();

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Nudge { repair: false });
    assert!(completion.evidence.mutated);
    assert_eq!(view.status, "running");
}

#[test]
fn an_actual_workspace_change_requires_current_verification() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("actual-change");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    init(&conn).unwrap();
    start(
        &conn,
        &TaskRequest::new("s", "t"),
        "r1",
        "change a file",
        &root,
        &[],
    )
    .unwrap();
    let edit = begin_action(&conn, "t", "r1", "edit_file", "edit fixture", &[], false).unwrap();
    std::fs::write(dir.0.join("changed.txt"), "new contents").unwrap();
    finish_action(&conn, "t", "r1", edit, Some(true), None, None).unwrap();

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Nudge { repair: false });
    assert!(completion.evidence.mutated);
    assert_eq!(view.status, "running");
}

#[test]
fn failed_candidate_keeps_the_task_active_until_a_passing_check() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("failed-check");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &root);
    record_check(&conn, "r1", 7);

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Nudge { repair: true });
    assert!(completion.reason.is_none());
    assert_eq!(
        completion.evidence.command.as_deref(),
        Some("fixture check")
    );
    assert_eq!(completion.evidence.exit_code, Some(7));
    assert_eq!(
        completion.evidence.detail.as_deref(),
        Some("Expected fixture text is missing")
    );
    assert_eq!(view.status, "running");

    record_check(&conn, "r1", 0);
    let (completion, view) = complete_candidate(&conn, "t", "r1", 1, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Pass);
    assert_eq!(completion.evidence.exit_code, Some(0));
    assert!(completion.evidence.detail.is_none());
    assert_eq!(view.status, "ended");
    assert_eq!(
        load(&conn, "s").unwrap().unwrap().reason.as_deref(),
        Some("completed")
    );
}

#[test]
fn repeated_failures_leave_a_resumable_task_with_the_original_plan_and_evidence() {
    use crate::agent_verify::{GateDecision, MAX_VERIFICATION_NUDGES};
    let dir = temp_workspace("repeated-failures");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &root);
    conn.execute(
        "UPDATE agent_tasks SET plan = '[{\"title\":\"repair fixture\"}]' WHERE task_id = 't'",
        [],
    )
    .unwrap();
    for nudge in 0..MAX_VERIFICATION_NUDGES {
        record_check(&conn, "r1", 7);
        let (completion, _) =
            complete_candidate(&conn, "t", "r1", nudge, true, "completed").unwrap();
        assert_eq!(completion.decision, GateDecision::Nudge { repair: true });
    }
    record_check(&conn, "r1", 7);
    let (completion, view) =
        complete_candidate(&conn, "t", "r1", MAX_VERIFICATION_NUDGES, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::GiveUp);
    assert_eq!(view.reason.as_deref(), Some("verification_failed"));
    assert_eq!(view.status, "interrupted");
    let resumed = start(
        &conn,
        &TaskRequest::resume("s", "t"),
        "r2",
        "",
        "ignored workspace",
        &[],
    )
    .unwrap();
    assert_eq!(resumed.goal, "goal");
    assert_eq!(resumed.workspace, root);
    assert_eq!(resumed.plan[0]["title"], "repair fixture");
    assert_eq!(resumed.verification.exit_code, Some(7));
    assert_eq!(resumed.actions.len(), 4);
}

#[test]
fn finalizing_rechecks_workspace_after_preliminary_pass_and_stop_hooks() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("recheck");
    let file = dir.0.join("sample.txt");
    std::fs::write(&file, "changed by task").unwrap();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &dir.0.to_string_lossy());
    record_check(&conn, "r1", 0);
    let (preliminary, view) = complete_candidate(&conn, "t", "r1", 0, false, "completed").unwrap();
    assert_eq!(preliminary.decision, GateDecision::Pass);
    assert_eq!(view.status, "running");

    let hook = begin_action(&conn, "t", "r1", "hook", "stop", &[], false).unwrap();
    finish_action(&conn, "t", "r1", hook, Some(true), None, None).unwrap();
    assert_eq!(current_verification(&conn, "t").unwrap().status, "passed");
    std::fs::write(file, "edited while preparing the final answer").unwrap();
    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Nudge { repair: false });
    assert_eq!(view.status, "running");
    assert_eq!(current_verification(&conn, "t").unwrap().status, "stale");
}

#[test]
fn editing_during_validation_makes_exit_zero_stale() {
    use crate::agent_verify::GateDecision;
    let dir = temp_workspace("edit-during-check");
    let file = dir.0.join("sample.txt");
    std::fs::write(&file, "version read by the command").unwrap();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &dir.0.to_string_lossy());

    let check = begin_action(&conn, "t", "r1", "run_command", "check", &[], true).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "version read by the command");
    std::fs::write(&file, "new version saved before the command returned").unwrap();
    finish_action(&conn, "t", "r1", check, Some(true), Some(0), None).unwrap();

    let (completion, view) = complete_candidate(&conn, "t", "r1", 0, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Nudge { repair: false });
    assert_eq!(view.verification.status, "stale");
    assert_eq!(view.status, "running");

    record_check(&conn, "r1", 0);
    let (completion, view) = complete_candidate(&conn, "t", "r1", 1, true, "completed").unwrap();
    assert_eq!(completion.decision, GateDecision::Pass);
    assert_eq!(view.verification.status, "passed");
    assert_eq!(view.status, "ended");
}

#[test]
fn an_older_interrupted_task_can_resume_only_in_its_session() {
    let dir = temp_workspace("older-task");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &root);
    record_check(&conn, "r1", 7);
    finish_task(&conn, "t", "r1", "verification_failed").unwrap();

    start(&conn, &TaskRequest::new("s", "new"), "r2", "new goal", "", &[]).unwrap();
    assert!(start(&conn, &TaskRequest::resume("s", "t"), "r3", "", "", &[]).is_err());
    finish_task(&conn, "new", "r2", "completed").unwrap();
    conn.execute("UPDATE agent_tasks SET updated_at = 0 WHERE task_id = 't'", []).unwrap();
    assert_eq!(load(&conn, "s").unwrap().unwrap().task_id, "new");
    let history = interrupted_tasks(&conn, "s").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].task_id, "t");
    assert!(interrupted_tasks(&conn, "other").unwrap().is_empty());
    assert!(start(&conn, &TaskRequest::resume("other", "t"), "r3", "", "", &[]).is_err());

    let resumed = start(&conn, &TaskRequest::resume("s", "t"), "r3", "", "", &[]).unwrap();
    assert_eq!(resumed.workspace, root);
    assert_eq!(resumed.goal, "goal");
    assert_eq!(resumed.verification.exit_code, Some(7));
    assert_eq!(load(&conn, "s").unwrap().unwrap().task_id, "t");
    assert!(interrupted_tasks(&conn, "s").unwrap().is_empty());
}

#[test]
fn rejected_terminal_write_has_no_completion_result() {
    let dir = temp_workspace("terminal-write");
    let root = dir.0.to_string_lossy();
    let conn = Connection::open_in_memory().unwrap();
    changed_task(&conn, &root);
    record_check(&conn, "r1", 0);
    conn.execute_batch(
        "CREATE TRIGGER fail_end BEFORE UPDATE OF status ON agent_tasks WHEN NEW.status = 'ended'
         BEGIN SELECT RAISE(ABORT, 'disk failure'); END;",
    )
    .unwrap();
    assert!(complete_candidate(&conn, "t", "r1", 0, true, "completed").is_err());
    assert_eq!(load(&conn, "s").unwrap().unwrap().status, "running");
    let ((), interrupted) = finish_task(&conn, "t", "r1", "storage_error").unwrap();
    assert_eq!(interrupted.reason.as_deref(), Some("storage_error"));
    assert_eq!(interrupted.status, "interrupted");
}
