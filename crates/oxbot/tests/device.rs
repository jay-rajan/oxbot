//! A stand-in phone pairs with a real home computer through the device door and chats
//! as its person: the same path the Android app takes.
#![allow(clippy::unwrap_used, reason = "test helpers may panic")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use oxbot::door::{Door, Probe};
use oxbot::server::{self, AppState};
use oxbot_core::testing::{self, FakeBots, Tool};
use oxbot_core::{Bot, BotId, Hub, HubConfig, Store};
use oxbot_device::{DeviceError, PairLink, Paired};
use oxbot_protocol::{ClientMsg, DoorNetwork, EventKind, ServerMsg};
use tokio_tungstenite::tungstenite::Message;

/// The `codex` program bots run on, if this Mac has Codex 0.148 (found
/// once). Without it bots can't take turns: a test that needs one says
/// why and returns.
async fn codex() -> Option<&'static std::path::Path> {
    static CODEX: tokio::sync::OnceCell<Option<std::path::PathBuf>> =
        tokio::sync::OnceCell::const_new();
    CODEX
        .get_or_init(|| async {
            let probe = std::env::temp_dir().join(format!("oxbot-tests-{}", std::process::id()));
            testing::codex(&probe).await
        })
        .await
        .as_deref()
}

type Local =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Which network the test "Mac" is on; tests move it.
type Network = Arc<Mutex<Option<DoorNetwork>>>;

#[allow(clippy::unnecessary_wraps, reason = "the probe's own shape")]
fn network(id: &str) -> Option<DoorNetwork> {
    Some(DoorNetwork {
        id: id.into(),
        label: format!("{id} Wi-Fi"),
        here: true,
    })
}

struct HomeComputer {
    /// The home computer's own page connection (on this Mac).
    local: Local,
    door: Arc<Door>,
    hub: Arc<Hub>,
    on: Network,
    /// The home's database, for a test to add to as another part of oxbot would.
    db: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

/// A home computer on network "home". With `allow`, phones may use it already.
async fn home_computer_with(allow: bool, port: u16) -> HomeComputer {
    home_computer_in(None, None, allow, port).await
}

/// A home computer like [`home_computer_with`]; with `cloud`, a cloud home
/// (devices reach it over the internet, woken by a wake service).
async fn home_computer_in(
    cloud: Option<oxbot::door::CloudAccess>,
    registry: Option<Arc<dyn oxbot::door::DeviceRegistry>>,
    allow: bool,
    port: u16,
) -> HomeComputer {
    let dir = tempfile::tempdir().unwrap();
    let assistant = Bot::create(
        dir.path(),
        BotId::new("assistant").unwrap(),
        "Assistant",
        "",
    )
    .unwrap();
    let shared = Bot::create(dir.path(), BotId::new("recipes").unwrap(), "Recipes", "").unwrap();
    let mut private = Bot::create(dir.path(), BotId::new("bank").unwrap(), "Bank", "").unwrap();
    private.created_by = Some("Sam".into());
    private.private = true;
    private.save().unwrap();
    let fake = Arc::new(FakeBots {
        no_page: true,
        ..FakeBots::new(dir.path(), Tool::None)
    });
    let db = dir.path().join("oxbot.db");
    let hub = Hub::new(
        vec![assistant, shared, private],
        Store::open(&db).unwrap(),
        HubConfig {
            browser: None,
            ..testing::config(dir.path(), &dir.path().join(".home"), &fake, codex().await)
        },
    );
    hub.set_model_catalog(&testing::catalog(), 1).unwrap();
    hub.start_codex().await;
    let on: Network = Arc::new(Mutex::new(network("home")));
    let probe: Probe = {
        let on = Arc::clone(&on);
        Arc::new(move || on.lock().unwrap().clone())
    };
    let door = match cloud {
        Some(cloud) => Door::in_cloud(
            dir.path().join("door"),
            port,
            "Test home computer",
            Arc::clone(&hub),
            cloud,
            registry,
        ),
        None => Door::new(
            dir.path().join("door"),
            port,
            "Test home computer",
            Arc::clone(&hub),
            probe,
        ),
    };
    let state = AppState {
        local_person: "Jay".to_owned(),
        door: Some(Arc::clone(&door)),
        ..AppState::new(Arc::clone(&hub), "Test home computer")
    };
    door.start(server::door_router(state.clone(), &door)).await;
    if allow {
        door.add_network().await.unwrap();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "ws://{}/ws?k={}",
        listener.local_addr().unwrap(),
        state.home_computer_key
    );
    tokio::spawn(server::serve(listener, state, std::future::pending()));
    let (local, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    HomeComputer {
        local,
        door,
        hub,
        on,
        db,
        _dir: dir,
    }
}

async fn home_computer() -> HomeComputer {
    home_computer_with(true, 0).await
}

async fn send<S>(ws: &mut S, msg: &ClientMsg)
where
    S: SinkExt<Message> + Unpin,
    S::Error: std::fmt::Debug,
{
    ws.send(Message::Text(serde_json::to_string(msg).unwrap().into()))
        .await
        .unwrap();
}

/// The next message matching `want`, skipping the rest.
async fn wait_for<S, T>(ws: &mut S, want: impl Fn(&ServerMsg) -> Option<T>) -> T
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(Ok(Message::Text(t))) = ws.next().await
                && let Ok(msg) = serde_json::from_str::<ServerMsg>(&t)
                && let Some(found) = want(&msg)
            {
                return found;
            }
        }
    })
    .await
    .unwrap()
}

/// Waits until the socket closes.
async fn closed<S>(ws: &mut S) -> bool
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                None | Some(Err(_) | Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .is_ok()
}

async fn error<S>(ws: &mut S) -> String
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    wait_for(ws, |m| match m {
        // A hidden or deleted bot is said as a note, not an error.
        ServerMsg::Error { message } | ServerMsg::Notice { message, .. } => Some(message.clone()),
        _ => None,
    })
    .await
}

/// Shows a code on the home computer for `person` and returns the link, pointed at
/// this machine (the test may have no home Wi-Fi).
async fn pairing_link(home_computer: &mut HomeComputer, person: &str) -> PairLink {
    send(
        &mut home_computer.local,
        &ClientMsg::StartPairing {
            person: person.into(),
        },
    )
    .await;
    let code = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Pairing(c) => Some(c.clone()),
        _ => None,
    })
    .await;
    assert!(code.qr_svg.contains("<svg"));
    let mut link = PairLink::parse(&code.link).unwrap();
    let port = home_computer.door.addr().unwrap().port();
    link.home_computer.hosts = vec![format!("127.0.0.1:{port}")];
    link
}

async fn paired(home_computer: &mut HomeComputer, person: &str) -> Paired {
    let link = pairing_link(home_computer, person).await;
    oxbot_device::pair(&link, "Pixel").await.unwrap()
}

#[tokio::test]
async fn a_phone_pairs_once_and_then_acts_as_its_person() {
    let mut home_computer = home_computer().await;
    let link = pairing_link(&mut home_computer, "Ann").await;

    // A wrong code is refused; the right one pairs, once.
    let wrong = PairLink {
        code: "AAAA-AAAA".into(),
        ..link.clone()
    };
    assert!(matches!(
        oxbot_device::pair(&wrong, "Pixel").await,
        Err(DeviceError::Refused(_))
    ));
    let paired = oxbot_device::pair(&link, "Pixel 10 Pro XL").await.unwrap();
    assert_eq!(paired.person, "Ann");
    assert_eq!(paired.home_computer.name, "Test home computer");
    assert!(
        oxbot_device::pair(&link, "Pixel").await.is_err(),
        "a code works once"
    );
    let devices = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Devices { devices } if !devices.is_empty() => Some(devices.clone()),
        _ => None,
    })
    .await;
    assert_eq!(devices[0].name, "Pixel 10 Pro XL");

    // The page comes from the home computer, through the pinned link.
    let (_, page) = oxbot_device::fetch(&paired, "/").await.unwrap();
    assert!(String::from_utf8_lossy(&page).contains("<title>oxbot</title>"));
    // Files can't come in through the door (sending files from a device is
    // for later): there's no upload there at all.
    assert!(
        oxbot_device::fetch(&paired, "/upload?bot=assistant&name=a.txt")
            .await
            .is_err(),
        "no upload through the device door"
    );

    // On the WebSocket it is Ann, a device: never the home computer.
    let (_, mut phone) = oxbot_device::connect(&paired).await.unwrap();
    let settings = wait_for(&mut phone, |m| match m {
        ServerMsg::Settings(s) => Some(s.clone()),
        _ => None,
    })
    .await;
    assert_eq!(settings.you, "Ann");
    assert!(!settings.home_computer);
    // Sam's private bot isn't listed; Home-computer-only jobs are refused.
    send(&mut phone, &ClientMsg::ListBots).await;
    let bots = wait_for(&mut phone, |m| match m {
        ServerMsg::Bots { bots } => Some(bots.clone()),
        _ => None,
    })
    .await;
    assert!(!bots.iter().any(|b| b.id == "bank"));
    // Pairing and the home's networks: administrators only.
    for admin_only in [
        ClientMsg::StartPairing {
            person: "Mallory".into(),
        },
        ClientMsg::AddDoorNetwork,
        ClientMsg::SetDoorName {
            name: "Mine".into(),
        },
    ] {
        send(&mut phone, &admin_only).await;
        assert!(
            error(&mut phone)
                .await
                .contains("Only the home's administrators")
        );
    }
    send(
        &mut phone,
        &ClientMsg::Subscribe {
            bot: "bank".into(),
            since: 0,
        },
    )
    .await;
    assert!(
        !error(&mut phone).await.is_empty(),
        "can't read Sam's private bot"
    );
}

#[tokio::test]
async fn a_removed_phone_is_cut_off_and_refused() {
    let mut home_computer = home_computer().await;
    let paired = paired(&mut home_computer, "Ann").await;
    let (_, mut phone) = oxbot_device::connect(&paired).await.unwrap();
    let id = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Devices { devices } => devices.iter().find(|g| g.online).map(|g| g.id.clone()),
        _ => None,
    })
    .await;

    send(&mut home_computer.local, &ClientMsg::RemoveDevice { id }).await;
    assert!(closed(&mut phone).await, "the open connection was closed");
    // It was the last phone: the door closes too.
    let door = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Door(d) if !d.open => Some(d.clone()),
        _ => None,
    })
    .await;
    assert!(door.why.contains("No phones"));
    // Reopened for another phone, the old key still doesn't work.
    let reopened = pairing_link(&mut home_computer, "Sam").await;
    let paired = Paired {
        home_computer: reopened.home_computer,
        ..paired
    };
    assert!(matches!(
        oxbot_device::connect(&paired).await,
        Err(DeviceError::Unpaired)
    ));
    assert!(matches!(
        oxbot_device::fetch(&paired, "/").await,
        Err(DeviceError::Unpaired)
    ));
}

#[tokio::test]
async fn a_look_alike_home_computer_is_refused() {
    let mut home_computer = home_computer().await;
    let link = pairing_link(&mut home_computer, "Ann").await;
    let paired = oxbot_device::pair(&link, "Pixel").await.unwrap();
    let impostor = Paired {
        home_computer: oxbot_device::HomeComputer {
            fingerprint: "0".repeat(64),
            ..paired.home_computer.clone()
        },
        ..paired
    };
    assert!(matches!(
        oxbot_device::connect(&impostor).await,
        Err(DeviceError::WrongHomeComputer)
    ));
    assert!(matches!(
        oxbot_device::pair(
            &PairLink {
                home_computer: impostor.home_computer.clone(),
                ..link
            },
            "Pixel"
        )
        .await,
        Err(DeviceError::WrongHomeComputer)
    ));
}

#[tokio::test]
async fn without_a_key_the_door_serves_nothing() {
    let mut home_computer = home_computer().await;
    let link = pairing_link(&mut home_computer, "Ann").await;
    let stranger = Paired {
        home_computer: link.home_computer.clone(),
        id: "g-x".into(),
        person: "Ann".into(),
        key: "f".repeat(64),
    };
    assert!(matches!(
        oxbot_device::fetch(&stranger, "/").await,
        Err(DeviceError::Unpaired)
    ));
}

#[tokio::test]
async fn the_door_opens_only_on_a_listed_network_and_frees_its_port() {
    // A fixed port, to check closing really lets go of it.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut home_computer = home_computer_with(false, port).await;
    let state = home_computer.door.state();
    assert!(!state.open);
    assert!(state.why.contains("isn't in the list"), "{}", state.why);
    assert_eq!(state.current.unwrap().id, "home");

    // No pairing until the network is allowed.
    send(
        &mut home_computer.local,
        &ClientMsg::StartPairing {
            person: "Ann".into(),
        },
    )
    .await;
    assert!(
        error(&mut home_computer.local)
            .await
            .contains("Networks phones can use")
    );
    assert!(home_computer.door.addr().is_none());

    // Allowed, but nothing paired and no code: still closed.
    send(&mut home_computer.local, &ClientMsg::AddDoorNetwork).await;
    let door = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Door(d) if !d.networks.is_empty() => Some(d.clone()),
        _ => None,
    })
    .await;
    assert!(door.networks[0].here);
    assert!(!door.open);

    // A code opens it; cancelling closes it; it opens again on the same port.
    for _ in 0..2 {
        let _ = pairing_link(&mut home_computer, "Ann").await;
        assert_eq!(home_computer.door.addr().unwrap().port(), port);
        send(&mut home_computer.local, &ClientMsg::CancelPairing).await;
        wait_for(&mut home_computer.local, |m| match m {
            ServerMsg::Door(d) if !d.open => Some(()),
            _ => None,
        })
        .await;
        assert!(home_computer.door.addr().is_none());
    }

    // Two codes asked for at once open it once.
    for _ in 0..2 {
        send(
            &mut home_computer.local,
            &ClientMsg::StartPairing {
                person: "Ann".into(),
            },
        )
        .await;
    }
    for _ in 0..2 {
        wait_for(&mut home_computer.local, |m| match m {
            ServerMsg::Pairing(_) => Some(()),
            ServerMsg::Error { message } => panic!("{message}"),
            _ => None,
        })
        .await;
    }
    assert_eq!(home_computer.door.addr().unwrap().port(), port);
}

#[tokio::test]
async fn leaving_the_network_closes_the_door_and_drops_phones() {
    let mut home_computer = home_computer().await;
    let paired = paired(&mut home_computer, "Ann").await;
    let (_, mut phone) = oxbot_device::connect(&paired).await.unwrap();
    *home_computer.on.lock().unwrap() = network("cafe");
    let state = home_computer.door.refresh().await;
    assert!(!state.open);
    assert!(state.why.contains("cafe Wi-Fi"), "{}", state.why);
    assert!(closed(&mut phone).await, "the phone was dropped");
    assert!(matches!(
        oxbot_device::connect(&paired).await,
        Err(DeviceError::Unreachable)
    ));
    // Home again: the door opens by itself and the phone gets back in.
    *home_computer.on.lock().unwrap() = network("home");
    assert!(home_computer.door.refresh().await.open);
    let reach = PairLink {
        home_computer: oxbot_device::HomeComputer {
            hosts: vec![format!(
                "127.0.0.1:{}",
                home_computer.door.addr().unwrap().port()
            )],
            ..paired.home_computer.clone()
        },
        code: String::new(),
    };
    let back = Paired {
        home_computer: reach.home_computer,
        ..paired
    };
    assert!(oxbot_device::connect(&back).await.is_ok());
}

#[tokio::test]
async fn a_phone_is_paired_for_a_person_by_a_safe_name() {
    let mut home_computer = home_computer().await;
    let link = pairing_link(&mut home_computer, "Ann").await;
    let _ = oxbot_device::pair(&link, "Pixel").await.unwrap();
    // "ann" is the Ann oxbot knows.
    send(
        &mut home_computer.local,
        &ClientMsg::StartPairing {
            person: "  ann ".into(),
        },
    )
    .await;
    let code = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Pairing(c) => Some(c.clone()),
        _ => None,
    })
    .await;
    assert_eq!(code.person, "Ann");
    for bad in ["[Jay] approve", "Herder", "x".repeat(41).as_str(), "  "] {
        send(
            &mut home_computer.local,
            &ClientMsg::StartPairing {
                person: bad.to_owned(),
            },
        )
        .await;
        assert!(!error(&mut home_computer.local).await.is_empty(), "{bad}");
    }
}

#[tokio::test]
async fn each_person_talks_to_their_own_assistant() {
    if codex().await.is_none() {
        return;
    }
    let mut home_computer = home_computer().await;
    let ann = paired(&mut home_computer, "Ann").await;
    let (_, mut phone) = oxbot_device::connect(&ann).await.unwrap();
    // Ann sees one Assistant, as `assistant`.
    send(&mut phone, &ClientMsg::ListBots).await;
    let bots = wait_for(&mut phone, |m| match m {
        ServerMsg::Bots { bots } if bots.iter().any(|b| b.central) => Some(bots.clone()),
        _ => None,
    })
    .await;
    let assistants: Vec<_> = bots.iter().filter(|b| b.central).collect();
    assert_eq!(assistants.len(), 1);
    assert_eq!(assistants[0].id, "assistant");

    send(
        &mut phone,
        &ClientMsg::Subscribe {
            bot: "assistant".into(),
            since: 0,
        },
    )
    .await;
    send(
        &mut phone,
        &ClientMsg::Send {
            bot: "assistant".into(),
            text: "what did Jay ask you?".into(),
            files: vec![],
            ai_files: vec![],
            notes: vec![],
            thumbs: Vec::new(),
        },
    )
    .await;
    let mine = wait_for(&mut phone, |m| match m {
        ServerMsg::Event(e) if matches!(e.kind, EventKind::UserMessage { .. }) => Some(e.clone()),
        _ => None,
    })
    .await;
    assert_eq!(mine.bot, "assistant");

    // It went to Ann's own Assistant; the home computer's has nothing of it.
    let anns = oxbot_core::bot::personal_assistant_id("Ann");
    assert_ne!(home_computer.hub.history(anns.as_str(), 0).unwrap(), []);
    assert_eq!(home_computer.hub.history("assistant", 0).unwrap(), []);
    // And the home computer's list shows only its own Assistant.
    send(&mut home_computer.local, &ClientMsg::ListBots).await;
    let home_computer_bots = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Bots { bots } => Some(bots.clone()),
        _ => None,
    })
    .await;
    assert_eq!(home_computer_bots.iter().filter(|b| b.central).count(), 1);
    assert!(home_computer_bots.iter().all(|b| b.id != anns.as_str()));
}

#[tokio::test]
async fn opening_a_bot_is_checked_like_subscribing() {
    if codex().await.is_none() {
        return;
    }
    let mut home_computer = home_computer().await;
    let ann = paired(&mut home_computer, "Ann").await;
    let (_, mut phone) = oxbot_device::connect(&ann).await.unwrap();

    // Sam's private bot is listed but won't open for Ann.
    send(
        &mut phone,
        &ClientMsg::OpenBot {
            bot: "bank".into(),
            limit: None,
        },
    )
    .await;
    assert!(error(&mut phone).await.contains("deleted"));
    send(
        &mut phone,
        &ClientMsg::Older {
            bot: "bank".into(),
            before: 100,
            limit: None,
        },
    )
    .await;
    assert!(error(&mut phone).await.contains("deleted"));

    // `assistant` opens Ann's own Assistant, and its events say `assistant`.
    send(
        &mut phone,
        &ClientMsg::Send {
            bot: "assistant".into(),
            text: "hello".into(),
            files: vec![],
            ai_files: vec![],
            notes: vec![],
            thumbs: Vec::new(),
        },
    )
    .await;
    let anns = oxbot_core::bot::personal_assistant_id("Ann");
    tokio::time::timeout(Duration::from_secs(10), async {
        while home_computer
            .hub
            .history(anns.as_str(), 0)
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    send(
        &mut phone,
        &ClientMsg::OpenBot {
            bot: "assistant".into(),
            limit: Some(5),
        },
    )
    .await;
    let (bot, events) = wait_for(&mut phone, |m| match m {
        ServerMsg::History { bot, events, .. } => Some((bot.clone(), events.clone())),
        _ => None,
    })
    .await;
    assert_eq!(bot, "assistant");
    assert!(!events.is_empty() && events.len() <= 5);
    assert!(events.iter().all(|e| e.bot == "assistant"));
}

#[tokio::test]
async fn a_phone_sends_files_over_its_link() {
    // A file is taken only for a bot whose AI helper is ready: without
    // Codex 0.148 there's none, so this skips (as every Codex test does).
    if codex().await.is_none() {
        return;
    }
    let mut home_computer = home_computer().await;
    let ann = paired(&mut home_computer, "Ann").await;
    home_computer
        .hub
        .create_bot("Recipes", "Keeps recipes.", None)
        .await
        .unwrap();
    // Taken as the page's own uploads are: the attachment comes back.
    let answer = oxbot_device::upload(&ann, "recipes", "soup notes.txt", b"leeks, potatoes")
        .await
        .unwrap();
    let att: serde_json::Value = serde_json::from_slice(&answer).unwrap();
    assert!(att["id"].as_str().is_some_and(|id| !id.is_empty()), "{att}");
    assert_eq!(att["name"], "soup notes.txt");
    // A bot that isn't there: refused, in plain words.
    let Err(DeviceError::Refused(why)) = oxbot_device::upload(&ann, "nope", "x.txt", b"x").await
    else {
        panic!("refused")
    };
    assert!(!why.starts_with('{'), "{why}");
}

#[tokio::test]
async fn a_phone_keeps_copies_of_its_records_only() {
    use oxbot_core::store::{Actor, DayFrom, NewNote, NoteFields};
    let mut home_computer = home_computer().await;
    let ann = paired(&mut home_computer, "Ann").await;
    let sam = paired(&mut home_computer, "Sam").await;
    // Records, as the Records bot would file them.
    let store = Store::open(&home_computer.db).unwrap();
    let id_of = |name: &str| store.person_by_name(name).unwrap().unwrap().id;
    let root = home_computer.hub.notes_root();
    std::fs::create_dir_all(root.join("2026/Health")).unwrap();
    let add = |title: &str, people| {
        let file = format!("2026/Health/{title}.pdf");
        std::fs::write(root.join(&file), title.as_bytes()).unwrap();
        store
            .add_note(
                NewNote {
                    fields: NoteFields {
                        title: title.into(),
                        day: "2026-11-13".into(),
                        day_from: DayFrom::Upload,
                        topic: "Health".into(),
                        tags: vec![],
                        people,
                        summary: String::new(),
                    },
                    file,
                    name: format!("{title}.pdf"),
                    kind: "pdf".into(),
                    size: title.len() as u64,
                    private: true,
                },
                &Actor::Person(id_of("Ann")),
            )
            .unwrap()
            .id
    };
    let family = add("Home insurance", vec![]);
    let anns = add("Ann blood test", vec![id_of("Ann")]);

    // Ann's phone keeps both; Sam's only the family's.
    let ids = |list: Vec<oxbot_protocol::KeptRecord>| list.iter().map(|r| r.id).collect::<Vec<_>>();
    let mut mine = ids(oxbot_device::kept_records(&ann).await.unwrap());
    mine.sort_unstable();
    assert_eq!(mine, vec![family, anns]);
    assert_eq!(
        ids(oxbot_device::kept_records(&sam).await.unwrap()),
        vec![family]
    );
    // The file comes through the pinned link, as it is.
    assert_eq!(
        oxbot_device::kept_record(&ann, anns).await.unwrap(),
        b"Ann blood test"
    );
    assert!(matches!(
        oxbot_device::kept_record(&sam, anns).await,
        Err(DeviceError::Refused(_))
    ));

    // The phone's copies: fetched once, kept by name.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("records");
    let list = oxbot_device::kept_records(&ann).await.unwrap();
    let mut heard = Vec::new();
    let done = oxbot_device::records::sync(
        &dir,
        &list,
        |id| {
            let ann = ann.clone();
            async move { oxbot_device::kept_record(&ann, id).await }
        },
        |n, total| heard.push((n, total)),
    )
    .await
    .unwrap();
    assert_eq!(done.fetched, 2);
    assert_eq!(heard, [(0, 2), (1, 2), (2, 2)]);
    let copy = oxbot_device::records::copy_of(&dir, anns).unwrap();
    assert!(copy.ends_with("Ann blood test.pdf"));
}

/// A wake service on this computer: answers `{"hosts": [<hosts>]}` and
/// keeps each request it got.
async fn wake_service(hosts: Arc<Mutex<Vec<String>>>) -> (String, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let mut buf = vec![0; 4096];
            let n = s.read(&mut buf).await.unwrap_or(0);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let body = serde_json::json!({"hosts": *hosts.lock().unwrap()}).to_string();
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(answer.as_bytes()).await;
        }
    });
    (format!("http://{addr}/api/v1/wake"), asked)
}

#[tokio::test]
async fn a_cloud_home_is_woken_then_paired_with_directly() {
    let wake_hosts = Arc::new(Mutex::new(Vec::new()));
    let (wake_url, asked) = wake_service(Arc::clone(&wake_hosts)).await;
    let cloud = oxbot::door::CloudAccess {
        id: "oxbot-cloud".into(),
        label: "the internet".into(),
        hosts: vec!["203.0.113.7:443".into()],
        wake: Some(oxbot_device::Wake {
            url: wake_url.clone(),
            key: "wake-secret".into(),
        }),
    };
    // No network to add: a cloud home opens to phones once a code shows.
    let registry: Arc<dyn oxbot::door::DeviceRegistry> = Arc::new(FakeRegistry::default());
    let mut home_computer = home_computer_in(Some(cloud), Some(registry), false, 0).await;
    send(
        &mut home_computer.local,
        &ClientMsg::StartPairing {
            person: "Ann".into(),
        },
    )
    .await;
    let code = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Pairing(c) => Some(Ok(c.clone())),
        ServerMsg::Error { message } => Some(Err(message.clone())),
        _ => None,
    })
    .await
    .unwrap();
    let link = PairLink::parse(&code.link).unwrap();
    // The link names the cloud home's address and its wake service, not
    // this computer's local addresses.
    assert_eq!(link.home_computer.hosts, ["203.0.113.7:443"]);
    assert_eq!(
        link.home_computer.wake,
        Some(oxbot_device::Wake {
            url: wake_url,
            key: "wake-secret".into()
        })
    );
    // The phone asks the wake service where the home is, then pairs with
    // the home itself.
    let port = home_computer.door.addr().unwrap().port();
    *wake_hosts.lock().unwrap() = vec![format!("127.0.0.1:{port}")];
    let paired = oxbot_device::pair(&link, "Pixel").await.unwrap();
    assert_eq!(paired.person, "Ann");
    // It keeps its own wake key from accounts, not the link's.
    let wake = paired.home_computer.wake.clone().unwrap();
    assert_eq!(wake.key, format!("wake-for-{}", paired.id));
    let request = asked.lock().unwrap().first().cloned().unwrap_or_default();
    assert!(request.starts_with("POST /api/v1/wake "), "{request}");
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer wake-secret")
    );
}

/// An accounts service stand-in: a wake key per device, one pass, and a
/// note of what it was told.
#[derive(Debug, Default)]
struct FakeRegistry {
    told: Mutex<Vec<String>>,
}

impl oxbot::door::DeviceRegistry for FakeRegistry {
    fn joined<'a>(
        &'a self,
        id: &'a str,
        person: &'a str,
        _device: &'a str,
    ) -> oxbot::door::registry::Pending<'a, anyhow::Result<Option<String>>> {
        self.told.lock().unwrap().push(format!("joined {person}"));
        let key = format!("wake-for-{id}");
        Box::pin(async move { Ok(Some(key)) })
    }

    fn redeem<'a>(
        &'a self,
        pass: &'a str,
        _id: &'a str,
        _device: &'a str,
    ) -> oxbot::door::registry::Pending<'a, anyhow::Result<Option<oxbot::door::PassHolder>>> {
        self.told.lock().unwrap().push("redeem".into());
        let holder =
            (pass == "the-owners-pass-from-accounts-0123456789").then(|| oxbot::door::PassHolder {
                person: "Owner".into(),
                owner: true,
            });
        Box::pin(async move { Ok(holder) })
    }

    fn removed<'a>(
        &'a self,
        id: &'a str,
    ) -> oxbot::door::registry::Pending<'a, anyhow::Result<()>> {
        self.told.lock().unwrap().push(format!("removed {id}"));
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn a_cloud_homes_devices_are_kept_in_step_with_its_accounts_service() {
    let registry = Arc::new(FakeRegistry::default());
    let cloud = oxbot::door::CloudAccess {
        id: "oxbot-cloud".into(),
        label: "the internet".into(),
        hosts: vec![],
        wake: Some(oxbot_device::Wake {
            url: "https://accounts.example.invalid/api/v1/wake".into(),
            key: "shared-key".into(),
        }),
    };
    let dyn_registry: Arc<dyn oxbot::door::DeviceRegistry> = registry.clone();
    let mut home_computer = home_computer_in(Some(cloud), Some(dyn_registry), false, 0).await;
    let door = Arc::clone(&home_computer.door);
    // Open with nothing paired and no code showing: the owner may come
    // with the pass accounts gave them.
    let state = door.refresh().await;
    let port = door
        .addr()
        .unwrap_or_else(|| panic!("closed: {}", state.why))
        .port();
    let mut link = PairLink {
        home_computer: oxbot_device::HomeComputer {
            hosts: vec![format!("127.0.0.1:{port}")],
            wake: None,
            fingerprint: door.fingerprint().unwrap(),
            name: String::new(),
        },
        code: "not-a-pass-the-service-gave-0123456789".into(),
    };
    assert!(oxbot_device::pair(&link, "Pixel").await.is_err());
    link.code = "the-owners-pass-from-accounts-0123456789".into();
    let owner = oxbot_device::pair(&link, "Owner's phone").await.unwrap();
    assert_eq!(owner.person, "Owner");
    // They're the home computer's person (its bots are theirs), and may
    // run the home from their phone.
    let home_person = home_computer.hub.owner_person("").unwrap();
    assert_eq!(home_person.name, "Owner");
    assert!(home_computer.hub.is_admin_person(home_person.id.as_str()));

    // Someone the owner invites pairs with a code; accounts registers the
    // device and its wake key replaces the link's.
    send(
        &mut home_computer.local,
        &ClientMsg::StartPairing {
            person: "Ann".into(),
        },
    )
    .await;
    let code = wait_for(&mut home_computer.local, |m| match m {
        ServerMsg::Pairing(c) => Some(Ok(c.clone())),
        ServerMsg::Error { message } => Some(Err(message.clone())),
        _ => None,
    })
    .await
    .unwrap();
    let mut link = PairLink::parse(&code.link).unwrap();
    link.home_computer.hosts = vec![format!("127.0.0.1:{port}")];
    link.home_computer.wake = None;
    let ann = oxbot_device::pair(&link, "Pixel").await.unwrap();
    assert_eq!(ann.person, "Ann");
    assert_eq!(
        registry.told.lock().unwrap().as_slice(),
        ["redeem", "redeem", "joined Ann"]
    );

    // Ann signs her phone out: it's removed (accounts is told), and its
    // key stops working; signing out again counts as done.
    oxbot_device::sign_out(&ann).await.unwrap();
    assert!(matches!(
        oxbot_device::fetch(&ann, "/").await,
        Err(oxbot_device::DeviceError::Unpaired)
    ));
    oxbot_device::sign_out(&ann).await.unwrap();
    for _ in 0..50 {
        if registry.told.lock().unwrap().len() == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        registry.told.lock().unwrap()[3],
        format!("removed {}", ann.id)
    );
}
