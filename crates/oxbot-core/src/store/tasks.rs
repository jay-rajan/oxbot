//! Task plans (`tasks`, migration 41): a bot's multi-step task with each
//! step's state, kept so the task goes on after a restart and can wait for
//! a person or a time (see `hub::tasks`).

use oxbot_protocol::{TaskStatus, TaskStep, TaskView};
use rusqlite::{OptionalExtension as _, Row, params};

use super::{Store, StoreError};

/// A task as stored: what the app sees, plus who started it and how many
/// restarts it went on after without getting further.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    /// The task.
    pub view: TaskView,
    /// Who started it: the turn's origin as JSON (`hub::engines::Origin`),
    /// so a resumed turn runs as the same person.
    pub origin: String,
    /// Restarts it went on after since its last step moved.
    pub resumes: u32,
}

fn status_text(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Running => "running",
        TaskStatus::WaitingPerson => "waiting_person",
        TaskStatus::WaitingTime => "waiting_time",
        TaskStatus::Done => "done",
        TaskStatus::Failed => "failed",
        TaskStatus::Stopped => "stopped",
    }
}

fn status_from(text: &str) -> TaskStatus {
    match text {
        "waiting_person" => TaskStatus::WaitingPerson,
        "waiting_time" => TaskStatus::WaitingTime,
        "done" => TaskStatus::Done,
        "failed" => TaskStatus::Failed,
        "stopped" => TaskStatus::Stopped,
        _ => TaskStatus::Running,
    }
}

/// The columns [`read_row`] reads, in order.
const COLUMNS: &str = "id, bot, title, status, origin, steps, current, revised, revision, \
                       resume_at_ms, resumes, created_ms, updated_ms";

fn read_row(r: &Row<'_>) -> rusqlite::Result<TaskRecord> {
    let steps: String = r.get(5)?;
    let status: String = r.get(3)?;
    Ok(TaskRecord {
        view: TaskView {
            id: r.get(0)?,
            bot: r.get(1)?,
            title: r.get(2)?,
            status: status_from(&status),
            // A row this build can't read keeps its task, without steps.
            steps: serde_json::from_str::<Vec<TaskStep>>(&steps).unwrap_or_default(),
            current: r.get(6)?,
            revised: r.get(7)?,
            revision: r.get(8)?,
            resume_at_ms: r.get(9)?,
            created_ms: r.get(11)?,
            updated_ms: r.get(12)?,
        },
        origin: r.get(4)?,
        resumes: r.get(10)?,
    })
}

impl Store {
    /// Saves `task` (a new one, or every field of an existing one).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn put_task(&self, task: &TaskRecord) -> Result<(), StoreError> {
        let v = &task.view;
        let steps = serde_json::to_string(&v.steps).unwrap_or_else(|_| "[]".to_owned());
        self.conn().execute(
            "INSERT INTO tasks (id, bot, title, status, origin, steps, current, revised, revision,
                                resume_at_ms, resumes, created_ms, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title, status = excluded.status, origin = excluded.origin,
                steps = excluded.steps, current = excluded.current, revised = excluded.revised,
                revision = excluded.revision, resume_at_ms = excluded.resume_at_ms,
                resumes = excluded.resumes, updated_ms = excluded.updated_ms",
            params![
                v.id,
                v.bot,
                v.title,
                status_text(v.status),
                task.origin,
                steps,
                v.current,
                v.revised,
                v.revision,
                v.resume_at_ms,
                task.resumes,
                v.created_ms,
                v.updated_ms,
            ],
        )?;
        Ok(())
    }

    /// The task `id`.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn task(&self, id: &str) -> Result<Option<TaskRecord>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM tasks WHERE id = ?1"),
                [id],
                read_row,
            )
            .optional()?)
    }

    /// `bot`'s open task (not done, failed or stopped), the newest if
    /// several.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn open_task(&self, bot: &str) -> Result<Option<TaskRecord>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM tasks
                     WHERE bot = ?1 AND status NOT IN ('done', 'failed', 'stopped')
                     ORDER BY created_ms DESC LIMIT 1"
                ),
                [bot],
                read_row,
            )
            .optional()?)
    }

    /// `bot`'s newest task, open or not.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn latest_task(&self, bot: &str) -> Result<Option<TaskRecord>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM tasks WHERE bot = ?1
                     ORDER BY created_ms DESC LIMIT 1"
                ),
                [bot],
                read_row,
            )
            .optional()?)
    }

    /// The address of `bot`'s stored page `handle` (`r12`), newest if
    /// several sessions used it: `Some("")` for a stored result that isn't
    /// a page, `None` if there's no such result.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn result_url(&self, bot: &str, handle: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT COALESCE(page_url, '') FROM loop_results
                 WHERE bot = ?1 AND handle = ?2 ORDER BY created_ms DESC LIMIT 1",
                [bot, handle],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Every bot's open tasks, oldest first.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn open_tasks(&self) -> Result<Vec<TaskRecord>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM tasks
             WHERE status NOT IN ('done', 'failed', 'stopped')
             ORDER BY created_ms"
        ))?;
        let rows = stmt.query_map([], read_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Tasks still open, and ones that ended since `since_ms`, oldest first
    /// (for a device that just connected: a card stays up a while after its
    /// task ends).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn shown_tasks(&self, since_ms: i64) -> Result<Vec<TaskRecord>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM tasks
             WHERE status NOT IN ('done', 'failed', 'stopped') OR updated_ms >= ?1
             ORDER BY created_ms"
        ))?;
        let rows = stmt.query_map([since_ms], read_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// When the soonest waiting task goes on (ms since the Unix epoch).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn next_task_wake(&self) -> Result<Option<i64>, StoreError> {
        Ok(self.conn().query_row(
            "SELECT MIN(resume_at_ms) FROM tasks
             WHERE status = 'waiting_time' AND resume_at_ms IS NOT NULL",
            [],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use oxbot_protocol::{StepKind, StepState};

    use super::*;

    fn task(id: &str, bot: &str, status: TaskStatus) -> TaskRecord {
        TaskRecord {
            view: TaskView {
                id: id.to_owned(),
                bot: bot.to_owned(),
                title: "Claim".to_owned(),
                status,
                steps: vec![TaskStep {
                    n: 1,
                    kind: StepKind::Do,
                    text: "Read the receipt".to_owned(),
                    state: StepState::Doing,
                    evidence: None,
                    why: None,
                    attempted_ms: None,
                }],
                current: Some(1),
                revised: None,
                revision: 0,
                resume_at_ms: (status == TaskStatus::WaitingTime).then_some(5_000),
                created_ms: 1_000,
                updated_ms: 1_000,
            },
            origin: "{}".to_owned(),
            resumes: 0,
        }
    }

    #[test]
    fn a_task_round_trips_and_only_open_ones_are_listed() {
        let store = Store::open_in_memory().unwrap();
        let mut a = task("t1", "claims", TaskStatus::Running);
        store.put_task(&a).unwrap();
        assert_eq!(store.task("t1").unwrap(), Some(a.clone()));
        assert_eq!(store.open_task("claims").unwrap(), Some(a.clone()));

        store
            .put_task(&task("t2", "other", TaskStatus::WaitingTime))
            .unwrap();
        assert_eq!(store.next_task_wake().unwrap(), Some(5_000));
        assert_eq!(store.open_tasks().unwrap().len(), 2);

        a.view.status = TaskStatus::Done;
        a.view.current = None;
        store.put_task(&a).unwrap();
        assert_eq!(store.open_task("claims").unwrap(), None);
        assert_eq!(store.open_tasks().unwrap().len(), 1);
    }
}
