//! Task plans (`hub::tasks`) with a scripted bot on Codex: a plan is
//! carried out step by step, a step left open is sent back, a check needs
//! the page that shows it, a task that was running goes on after a restart
//! (and an action that may have gone through is checked first), and a task
//! that waits goes on when its time comes.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers may panic"
)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use oxbot_core::Store;
use oxbot_core::hub::Hub;
use oxbot_core::store::TaskRecord;
use oxbot_core::testing::{self, FakeBots, Tool};
use oxbot_protocol::{EventKind, ServerMsg, StepKind, StepState, TaskStatus, TaskStep, TaskView};
use serde_json::json;
use tokio::sync::OnceCell;

static CODEX: OnceCell<Option<std::path::PathBuf>> = OnceCell::const_new();

async fn codex() -> Option<&'static Path> {
    CODEX
        .get_or_init(|| async {
            let probe =
                std::env::temp_dir().join(format!("oxbot-task-tests-{}", std::process::id()));
            testing::codex(&probe).await
        })
        .await
        .as_deref()
}

fn call(tool: &str, args: serde_json::Value) -> Tool {
    Tool::Call(format!("mcp__oxbot__{tool}"), args)
}

fn start() -> Tool {
    call(
        "start_task",
        json!({"title": "Dental claim", "steps": [
            {"kind": "do", "text": "Read the receipt"},
            {"kind": "check", "text": "See the claim listed"},
        ]}),
    )
}

/// A hub with task plans on and the bot `claims`, whose messages take
/// `tools` in turn (then none), on the store at `dir/oxbot.db`.
async fn hub(dir: &Path, tools: Vec<Tool>) -> (Arc<Hub>, Arc<FakeBots>) {
    let bots = dir.join("bots");
    let all = testing::bots(&bots, &["claims"]);
    let fake = Arc::new(FakeBots {
        tools,
        no_page: true,
        ..FakeBots::new(&bots, Tool::None)
    });
    let mut config = testing::config(&bots, &dir.join("home"), &fake, codex().await);
    config.task_plans = true;
    let hub = Hub::new(all, Store::open(&dir.join("oxbot.db")).unwrap(), config);
    hub.set_model_catalog(&testing::catalog(), 1).unwrap();
    hub.start_codex().await;
    hub.owner_person("Jay").unwrap();
    (hub, fake)
}

/// The task's state once `done` says so (or after a minute).
async fn task_when(
    updates: &mut tokio::sync::broadcast::Receiver<ServerMsg>,
    done: impl Fn(&TaskView) -> bool,
) -> TaskView {
    tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            if let Ok(ServerMsg::TaskChanged { task, .. }) = updates.recv().await
                && done(&task)
            {
                return task;
            }
        }
    })
    .await
    .expect("the task got there")
}

/// Two days from now at 9:00, as `wait_until` takes it.
fn in_two_days() -> String {
    (chrono::Utc::now() + chrono::Duration::days(2))
        .format("%Y-%m-%dT09:00")
        .to_string()
}

fn everything_said(fake: &FakeBots) -> String {
    fake.requests().join("\n")
}

#[tokio::test]
async fn a_plan_is_carried_out_one_step_at_a_time() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (hub, fake) = hub(
        tmp.path(),
        vec![
            start(),
            call("step_done", json!({"note": "Total $185.40"})),
            call(
                "step_done",
                json!({"note": "Claim CLM-1 listed", "url": "https://insurer.example.com/claims/1"}),
            ),
        ],
    )
    .await;
    let mut updates = hub.subscribe();
    hub.send("claims", "file my dental claim", Some("Jay"))
        .await
        .unwrap();

    let done = task_when(&mut updates, |t| t.status == TaskStatus::Done).await;
    assert_eq!(done.title, "Dental claim");
    assert!(done.steps.iter().all(|s| s.state == StepState::Done));
    assert_eq!(
        done.steps[1].evidence.as_ref().unwrap().url.as_deref(),
        Some("https://insurer.example.com/claims/1")
    );
    assert_eq!(done.current, None);
    // The chat marks where it started; each turn that left a step open was
    // sent back with the step it's on.
    assert!(hub.history("claims", 0).unwrap().iter().any(|e| matches!(
        &e.kind,
        EventKind::Task { title, steps: 2, .. } if title == "Dental claim"
    )));
    let said = everything_said(&fake);
    assert!(said.contains("isn't finished"), "{said}");
    assert!(said.contains("Now step 2: See the claim listed"), "{said}");
    hub.shutdown().await;
}

#[tokio::test]
async fn a_check_needs_the_page_and_a_bot_that_stops_short_is_sent_back_three_times() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (hub, fake) = hub(
        tmp.path(),
        vec![
            start(),
            call("step_done", json!({"note": "Total $185.40"})),
            // A check with no page: refused.
            call("step_done", json!({"note": "It's there"})),
        ],
    )
    .await;
    let mut updates = hub.subscribe();
    hub.send("claims", "file my dental claim", Some("Jay"))
        .await
        .unwrap();

    // Sent back after each turn while step 2 is open, then left for the
    // person.
    let waiting = task_when(&mut updates, |t| t.status == TaskStatus::WaitingPerson).await;
    assert_eq!(waiting.current, Some(2));
    assert_eq!(waiting.steps[0].state, StepState::Done);
    assert!(
        fake.heard()
            .iter()
            .any(|r| r.contains("needs the page that shows it")),
        "{:?}",
        fake.heard()
    );
    // Sent back no more than that: it waits for the person now.
    assert!(everything_said(&fake).contains("isn't finished"));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        hub.shown_tasks().first().map(|t| t.status),
        Some(TaskStatus::WaitingPerson)
    );
    hub.shutdown().await;
}

/// A task of `claims` left running at `step` (an `act` step, attempted if
/// `attempted`), as a stop would leave it.
fn left_running(store: &Store, attempted: bool) {
    let step = |n, kind, text: &str, state| TaskStep {
        n,
        kind,
        text: text.to_owned(),
        state,
        evidence: None,
        why: None,
        attempted_ms: None,
    };
    let mut submit = step(2, StepKind::Act, "Submit the claim", StepState::Doing);
    if attempted {
        submit.state = StepState::Attempted;
        submit.attempted_ms = Some(1);
    }
    store
        .put_task(&TaskRecord {
            view: TaskView {
                id: "task_left".to_owned(),
                bot: "claims".to_owned(),
                title: "Dental claim".to_owned(),
                status: TaskStatus::Running,
                steps: vec![
                    step(1, StepKind::Do, "Fill in the form", StepState::Done),
                    submit,
                ],
                current: Some(2),
                revised: None,
                revision: 0,
                resume_at_ms: None,
                created_ms: 1,
                updated_ms: 1,
            },
            origin: "{}".to_owned(),
            resumes: 0,
        })
        .unwrap();
}

#[tokio::test]
async fn a_running_task_goes_on_after_a_restart_and_checks_an_action_first() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    left_running(&Store::open(&tmp.path().join("oxbot.db")).unwrap(), true);
    // It found the claim went through before the stop.
    let (hub, fake) = hub(
        tmp.path(),
        vec![call(
            "step_check",
            json!({"found": true, "note": "Claim CLM-7 is listed", "url": "https://insurer.example.com/claims/7"}),
        )],
    )
    .await;
    let mut updates = hub.subscribe();

    // Nobody writes: it goes on by itself.
    let done = task_when(&mut updates, |t| t.status == TaskStatus::Done).await;
    assert_eq!(done.steps[1].state, StepState::Done);
    let said = everything_said(&fake);
    assert!(
        said.contains("oxbot restarted while you were on it"),
        "{said}"
    );
    assert!(
        said.contains("isn't known whether it went through"),
        "{said}"
    );
    assert!(hub.history("claims", 0).unwrap().iter().any(|e| matches!(
        &e.kind,
        EventKind::Note { text } if text == "Going on with \"Dental claim\" at step 2."
    )));
    hub.shutdown().await;
}

#[tokio::test]
async fn a_waiting_task_wakes_the_home_and_goes_on_at_its_time() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (hub, fake) = hub(
        tmp.path(),
        vec![
            call(
                "start_task",
                json!({"title": "Reimbursement", "steps": [
                    {"kind": "wait", "text": "Wait for the insurer"},
                    {"kind": "check", "text": "See the reimbursement"},
                ]}),
            ),
            call(
                "wait_until",
                json!({"at": in_two_days(), "why": "5 business days"}),
            ),
        ],
    )
    .await;
    let mut updates = hub.subscribe();
    hub.send("claims", "check my reimbursement next week", Some("Jay"))
        .await
        .unwrap();

    let waiting = task_when(&mut updates, |t| t.status == TaskStatus::WaitingTime).await;
    let at = waiting.resume_at_ms.unwrap();
    assert_eq!(
        hub.next_scheduled_run(),
        Some(at),
        "a sleeping home is woken for it"
    );

    // Its time comes: the wait step is done, and the bot goes on.
    hub.wake_tasks(at);
    let going = task_when(&mut updates, |t| t.status == TaskStatus::Running).await;
    assert_eq!(going.current, Some(2));
    assert_eq!(going.steps[0].state, StepState::Done);
    tokio::time::timeout(Duration::from_secs(60), async {
        while !everything_said(&fake).contains("the time it waited for came") {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the bot was woken");
    hub.shutdown().await;
}

#[tokio::test]
async fn without_task_plans_a_bot_has_no_task_tools() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let bots = tmp.path().join("bots");
    let all = testing::bots(&bots, &["claims"]);
    let fake = Arc::new(FakeBots {
        tools: vec![start()],
        no_page: true,
        ..FakeBots::new(&bots, Tool::None)
    });
    let config = testing::config(&bots, &tmp.path().join("home"), &fake, codex().await);
    let hub = Hub::new(all, Store::open_in_memory().unwrap(), config);
    hub.set_model_catalog(&testing::catalog(), 1).unwrap();
    hub.start_codex().await;
    let mut updates = hub.subscribe();
    hub.send("claims", "file my dental claim", Some("Jay"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(ServerMsg::Event(e)) = updates.recv().await
                && matches!(e.kind, EventKind::TurnDone { .. })
            {
                return;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(hub.shown_tasks(), []);
    // The household's setting turns them on (off by default).
    assert!(!hub.task_plans_on());
    hub.set_task_plans(true).unwrap();
    assert!(hub.task_plans_on());
    hub.set_task_plans(false).unwrap();
    assert!(!hub.task_plans_on());
    assert!(
        !fake.requests().iter().any(|r| r.contains("start_task")),
        "no task tools, no task rules"
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn a_submit_step_isnt_done_until_its_action_ran() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (hub, fake) = hub(
        tmp.path(),
        vec![
            call(
                "start_task",
                json!({"title": "Test order", "steps": [
                    {"kind": "act", "text": "Submit the order form"},
                    {"kind": "check", "text": "See the response"},
                ]}),
            ),
            // Claims it with a page, without submitting: refused.
            call(
                "step_done",
                json!({"note": "Form filled", "url": "https://httpbin.org/forms/post"}),
            ),
        ],
    )
    .await;
    let mut updates = hub.subscribe();
    hub.send("claims", "submit the test order", Some("Jay"))
        .await
        .unwrap();
    let waiting = task_when(&mut updates, |t| t.status == TaskStatus::WaitingPerson).await;
    assert_eq!(waiting.current, Some(1));
    assert_eq!(waiting.steps[0].state, StepState::Doing);
    assert!(
        fake.heard()
            .iter()
            .any(|r| r.contains("its action hasn't run")),
        "{:?}",
        fake.heard()
    );
    hub.shutdown().await;
}

#[tokio::test]
async fn starting_over_replaces_the_running_plan_from_step_one() {
    if codex().await.is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let car = |fresh: bool| {
        call(
            "start_task",
            json!({"title": "Car claim", "fresh": fresh, "steps": [
                {"kind": "do", "text": "Open the insurer's sign-in page"},
                {"kind": "check", "text": "See the claim listed"},
            ]}),
        )
    };
    // The dental plan starts; told to start over, the bot first tries a
    // new plan without fresh (refused, told how), then with it.
    let (hub, fake) = hub(tmp.path(), vec![start(), car(false), car(true)]).await;
    let mut updates = hub.subscribe();
    hub.send("claims", "file my dental claim", Some("Jay"))
        .await
        .unwrap();
    let car_task = task_when(&mut updates, |t| t.title == "Car claim").await;
    assert_eq!(car_task.status, TaskStatus::Running);
    assert_eq!(car_task.current, Some(1), "from step 1");
    let said = everything_said(&fake);
    assert!(said.contains("fresh: true"), "the refusal says how to start over");
    let store = Store::open(&tmp.path().join("oxbot.db")).unwrap();
    let open = store.open_task("claims").unwrap().unwrap();
    assert_eq!(open.view.title, "Car claim");
    let dental: Vec<TaskRecord> = store
        .shown_tasks(0)
        .unwrap()
        .into_iter()
        .filter(|t| t.view.title == "Dental claim")
        .collect();
    assert_eq!(dental.len(), 1);
    assert_eq!(dental[0].view.status, TaskStatus::Stopped);
    assert_eq!(
        dental[0].view.revised.as_deref(),
        Some("Started over: \"Car claim\"")
    );
}
