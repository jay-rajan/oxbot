//! Settings → Activity's log (`net_log`): the home's exchanges with the
//! outside world that people care about: bots' visits to websites and
//! questions to the AI. Sizes, places, outcomes and how many details were
//! masked only: never what was said, nor which model answered. Repeats
//! (the same bot, the same site or the AI, within [`MERGE_MS`]) add to one
//! row, so a turn of twenty questions is one line. Devices connecting and
//! oxbot's own calls aren't kept. Rows go after [`KEEP_NET_DAYS`].

use std::collections::BTreeMap;

use oxbot_engine::{CallKind, CallRecord};
use oxbot_protocol::{NetKind, NetTotals};
use oxbot_relay::AiExchange;
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use serde::{Deserialize, Serialize};

use super::{Store, StoreError};

/// How long rows are kept, in days.
pub const KEEP_NET_DAYS: i64 = 14;

/// A repeat this soon after a row's last exchange adds to that row.
pub const MERGE_MS: i64 = 10 * 60_000;

const DAY_MS: i64 = 86_400_000;

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// What an AI row says.
pub const ASKED_AI: &str = "asked the AI";

/// What a row says beyond its columns (kept as JSON in `detail`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetDetail {
    /// How long it took (a device: how long it stayed connected); a row
    /// of several, their total.
    #[serde(default)]
    pub ms: u64,
    /// How many exchanges the row holds (0 in rows from before: one).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: u32,
    /// The last exchange's end (ms since the Unix epoch), for adding a
    /// repeat to the row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ms: Option<i64>,
    /// `ok`, or a short plain reason.
    #[serde(default)]
    pub outcome: String,
    /// Personal details swapped for stand-ins, by kind → how many.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub swapped: BTreeMap<String, u32>,
    /// AI: the model that answered (its id). Not written any more; rows
    /// from before may have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// AI: input tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_in: Option<u64>,
    /// AI: output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_out: Option<u64>,
    /// Websites: pages read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    /// Websites: other sites the pages pulled from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_hosts: Option<u32>,
    /// Devices: when it disconnected (ms since the Unix epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<i64>,
}

/// One stored exchange.
#[derive(Debug, Clone, PartialEq)]
pub struct NetRecord {
    /// Its id (0 before it's stored).
    pub id: i64,
    /// When it happened (ms since the Unix epoch).
    pub ts_ms: i64,
    /// What kind.
    pub kind: NetKind,
    /// The name shown when it was written (a bot's, a device's, `oxbot`).
    pub who: String,
    /// The bot's id.
    pub bot: Option<String>,
    /// The person's id.
    pub person: Option<String>,
    /// The device's id.
    pub device: Option<String>,
    /// Where it went.
    pub host: String,
    /// What it was, in plain words.
    pub label: String,
    /// Bytes sent.
    pub bytes_up: u64,
    /// Bytes received.
    pub bytes_down: u64,
    /// What it cost, in US dollars.
    pub cost_usd: Option<f64>,
    /// The rest.
    pub detail: NetDetail,
}

impl NetRecord {
    /// A row of `kind` at `ts_ms`, everything else empty.
    #[must_use]
    pub fn new(kind: NetKind, ts_ms: i64) -> Self {
        Self {
            id: 0,
            ts_ms,
            kind,
            who: String::new(),
            bot: None,
            person: None,
            device: None,
            host: String::new(),
            label: String::new(),
            bytes_up: 0,
            bytes_down: 0,
            cost_usd: None,
            detail: NetDetail::default(),
        }
    }
}

/// Which rows someone may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetScope {
    /// Every row (the owner).
    All,
    /// A person: rows of their own bots, of their own devices, and
    /// questions to the AI made for them.
    Person {
        /// Their person id.
        id: String,
        /// The ids of their own bots.
        bots: Vec<String>,
    },
    /// No rows (kid accounts).
    Nothing,
}

impl NetScope {
    /// The `WHERE` condition for this scope, adding its values to `args`.
    /// `None`: no row.
    fn condition(&self, args: &mut Vec<SqlValue>) -> Option<String> {
        match self {
            Self::All => Some("1".to_owned()),
            Self::Nothing => None,
            Self::Person { id, bots } => {
                args.push(SqlValue::Text(id.clone()));
                let me = args.len();
                let mut cond = format!("(person = ?{me} AND kind IN ('ai', 'device'))");
                if !bots.is_empty() {
                    let mut marks = Vec::with_capacity(bots.len());
                    for b in bots {
                        args.push(SqlValue::Text(b.clone()));
                        marks.push(format!("?{}", args.len()));
                    }
                    cond = format!(
                        "({cond} OR (bot IN ({}) AND kind IN ('ai', 'website')))",
                        marks.join(", ")
                    );
                }
                Some(cond)
            }
        }
    }
}

const SELECT: &str = "SELECT id, ts_ms, kind, who, bot, person, device, host, label, bytes_up,
                             bytes_down, cost_usd, detail FROM net_log";

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_u64(n: i64) -> u64 {
    u64::try_from(n.max(0)).unwrap_or(0)
}

fn record(r: &Row<'_>) -> rusqlite::Result<NetRecord> {
    let kind: String = r.get(2)?;
    let detail: String = r.get(12)?;
    Ok(NetRecord {
        id: r.get(0)?,
        ts_ms: r.get(1)?,
        kind: NetKind::from_name(&kind).unwrap_or(NetKind::Oxbot),
        who: r.get(3)?,
        bot: r.get(4)?,
        person: r.get(5)?,
        device: r.get(6)?,
        host: r.get(7)?,
        label: r.get(8)?,
        bytes_up: to_u64(r.get(9)?),
        bytes_down: to_u64(r.get(10)?),
        cost_usd: r.get(11)?,
        detail: serde_json::from_str(&detail).unwrap_or_default(),
    })
}

fn detail_json(detail: &NetDetail) -> String {
    serde_json::to_string(detail).unwrap_or_else(|_| "{}".to_owned())
}

/// `scope`'s condition, and `kind`'s when given; `None`: no row.
fn conditions(
    scope: &NetScope,
    kind: Option<NetKind>,
    args: &mut Vec<SqlValue>,
) -> Option<Vec<String>> {
    let mut conds = vec![scope.condition(args)?];
    if let Some(kind) = kind {
        args.push(SqlValue::Text(kind.as_str().to_owned()));
        conds.push(format!("kind = ?{}", args.len()));
    }
    Some(conds)
}

/// When `row`'s last exchange ended.
fn last_end(row: &NetRecord) -> i64 {
    row.detail
        .last_ms
        .unwrap_or_else(|| row.ts_ms + i64::try_from(row.detail.ms).unwrap_or(0))
}

/// `rec` added to `row`: sizes, cost, time, masked details and pages
/// summed; the row's outcome is the newest one that didn't go well.
fn add_into(row: &mut NetRecord, rec: &NetRecord) {
    let d = &mut row.detail;
    d.count = d.count.max(1) + 1;
    d.ms += rec.detail.ms;
    let end = rec.ts_ms + i64::try_from(rec.detail.ms).unwrap_or(0);
    d.last_ms = Some(d.last_ms.map_or(end, |last| last.max(end)));
    row.ts_ms = row.ts_ms.min(rec.ts_ms);
    for (kind, n) in &rec.detail.swapped {
        *d.swapped.entry(kind.clone()).or_insert(0) += n;
    }
    if rec.detail.outcome != "ok" && !rec.detail.outcome.is_empty() {
        d.outcome.clone_from(&rec.detail.outcome);
    }
    if let Some(pages) = rec.detail.pages {
        let total = d.pages.unwrap_or(0) + pages;
        d.pages = Some(total);
        row.label = match total {
            0 => "kept loading".to_owned(),
            1 => "read 1 page".to_owned(),
            n => format!("read {n} pages"),
        };
    }
    if let Some(other) = rec.detail.other_hosts {
        d.other_hosts = Some(d.other_hosts.unwrap_or(0).max(other));
    }
    row.bytes_up += rec.bytes_up;
    row.bytes_down += rec.bytes_down;
    row.cost_usd = match (row.cost_usd, rec.cost_usd) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    };
}

/// Where every question to the AI goes.
pub const AI_HOST: &str = "openrouter.ai";

/// A model request's outcome (the meter's, or oxbot's own words) in
/// plain words.
#[must_use]
pub fn plain_outcome(outcome: &str) -> String {
    match outcome {
        "ok" => "ok",
        "cancelled" => "stopped",
        "rate_limited" | "busy" => "the model was busy",
        "daily_limit" => "the daily limit was reached",
        o if o.starts_with("error:") => "failed",
        o => o,
    }
    .to_owned()
}

/// A question to the AI as the relay noted it.
fn ai_record(row: &AiExchange) -> NetRecord {
    NetRecord {
        who: row.bot.clone(),
        bot: Some(row.bot.clone()).filter(|b| !b.is_empty()),
        person: row.person.clone(),
        host: AI_HOST.to_owned(),
        label: ASKED_AI.to_owned(),
        bytes_up: row.bytes_up,
        bytes_down: row.bytes_down,
        cost_usd: Some(row.cost_usd),
        detail: NetDetail {
            ms: row.ms,
            outcome: plain_outcome(&row.outcome),
            swapped: row.swapped.clone(),
            ..NetDetail::default()
        },
        ..NetRecord::new(NetKind::Ai, row.ts_ms)
    }
}

/// A helper request (a page question, a judge, a summary) that didn't go
/// through the relay: its sizes aren't measured.
fn call_record(c: &CallRecord) -> NetRecord {
    NetRecord {
        who: c.bot.clone(),
        bot: Some(c.bot.clone()).filter(|b| !b.is_empty()),
        person: c.person.clone(),
        host: AI_HOST.to_owned(),
        label: ASKED_AI.to_owned(),
        cost_usd: Some(c.cost_usd),
        detail: NetDetail {
            ms: c.latency_ms,
            outcome: plain_outcome(&c.outcome),
            ..NetDetail::default()
        },
        ..NetRecord::new(NetKind::Ai, c.ts_ms)
    }
}

impl Store {
    /// Notes a question to the AI the relay sent. Only logged if it fails.
    pub fn note_ai(&self, row: &AiExchange) {
        if let Err(err) = self.add_net(&ai_record(row)) {
            tracing::warn!(%err, "couldn't note a question to the AI");
        }
    }

    /// Notes a model request that didn't go through the relay (a helper's:
    /// page questions, judging, summaries); the relay notes its own (a
    /// chat step). Only logged if it fails.
    pub fn note_call(&self, c: &CallRecord) {
        if c.kind == CallKind::Chat {
            return;
        }
        if let Err(err) = self.add_net(&call_record(c)) {
            tracing::warn!(%err, "couldn't note a question to the AI");
        }
    }

    /// Stores one exchange, or adds it to the row it repeats (the same
    /// kind, bot, person and place, within [`MERGE_MS`] of that row's last
    /// one); returns the row's id. Devices and oxbot's own calls aren't
    /// kept (0).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn add_net(&self, rec: &NetRecord) -> Result<i64, StoreError> {
        if matches!(rec.kind, NetKind::Device | NetKind::Oxbot) {
            return Ok(0);
        }
        let conn = self.conn();
        let last = conn
            .query_row(
                &format!(
                    "{SELECT} WHERE kind = ?1 AND IFNULL(bot, '') = IFNULL(?2, '')
                       AND IFNULL(person, '') = IFNULL(?3, '') AND host = ?4
                     ORDER BY id DESC LIMIT 1"
                ),
                params![rec.kind.as_str(), rec.bot, rec.person, rec.host],
                record,
            )
            .optional()?;
        // Exchanges overlap (a question is noted when it finishes, stamped
        // when it started), so one that started a little before the row
        // still belongs to it.
        if let Some(mut row) =
            last.filter(|r| rec.ts_ms - last_end(r) <= MERGE_MS && r.ts_ms - rec.ts_ms <= MERGE_MS)
        {
            add_into(&mut row, rec);
            conn.execute(
                "UPDATE net_log SET ts_ms = ?7, label = ?2, bytes_up = ?3, bytes_down = ?4,
                                    cost_usd = ?5, detail = ?6 WHERE id = ?1",
                params![
                    row.id,
                    row.label,
                    to_i64(row.bytes_up),
                    to_i64(row.bytes_down),
                    row.cost_usd,
                    detail_json(&row.detail),
                    row.ts_ms,
                ],
            )?;
            return Ok(row.id);
        }
        let mut rec = rec.clone();
        rec.detail.count = 1;
        rec.detail.last_ms = Some(rec.ts_ms + i64::try_from(rec.detail.ms).unwrap_or(0));
        let rec = &rec;
        conn.execute(
            "INSERT INTO net_log (ts_ms, kind, who, bot, person, device, host, label, bytes_up,
                                  bytes_down, cost_usd, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                rec.ts_ms,
                rec.kind.as_str(),
                rec.who,
                rec.bot,
                rec.person,
                rec.device,
                rec.host,
                rec.label,
                to_i64(rec.bytes_up),
                to_i64(rec.bytes_down),
                rec.cost_usd,
                detail_json(&rec.detail),
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Finishes row `id` (a device that disconnected): its sizes and
    /// detail.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn finish_net(
        &self,
        id: i64,
        bytes_up: u64,
        bytes_down: u64,
        detail: &NetDetail,
    ) -> Result<(), StoreError> {
        self.conn().execute(
            "UPDATE net_log SET bytes_up = ?2, bytes_down = ?3, detail = ?4 WHERE id = ?1",
            params![
                id,
                to_i64(bytes_up),
                to_i64(bytes_down),
                detail_json(detail)
            ],
        )?;
        Ok(())
    }

    /// Rows still marked `outcome` (devices left `connected` by an oxbot
    /// that stopped) are marked `ended`. Returns how many.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn end_open_net(&self, outcome: &str) -> Result<usize, StoreError> {
        Ok(self.conn().execute(
            "UPDATE net_log SET detail = json_set(detail, '$.outcome', 'ended')
             WHERE kind = 'device' AND json_extract(detail, '$.outcome') = ?1",
            [outcome],
        )?)
    }

    /// The newest rows `scope` may see, of `kind` if given, older than
    /// `before_ms` if given, at most `limit`; and whether older ones exist.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn net_log(
        &self,
        scope: &NetScope,
        kind: Option<NetKind>,
        before_ms: Option<i64>,
        limit: u32,
    ) -> Result<(Vec<NetRecord>, bool), StoreError> {
        let mut args = Vec::new();
        let Some(mut conds) = conditions(scope, kind, &mut args) else {
            return Ok((Vec::new(), false));
        };
        if let Some(before) = before_ms {
            args.push(SqlValue::Integer(before));
            conds.push(format!("ts_ms < ?{}", args.len()));
        }
        args.push(SqlValue::Integer(i64::from(limit) + 1));
        let sql = format!(
            "{SELECT} WHERE {} ORDER BY ts_ms DESC, id DESC LIMIT ?{}",
            conds.join(" AND "),
            args.len()
        );
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt
            .query_map(params_from_iter(args), record)?
            .collect::<Result<Vec<_>, _>>()?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        Ok((rows, more))
    }

    /// Sums of the rows `scope` may see since `since_ms`, of `kind` if
    /// given.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn net_totals(
        &self,
        scope: &NetScope,
        kind: Option<NetKind>,
        since_ms: i64,
    ) -> Result<NetTotals, StoreError> {
        let mut args = Vec::new();
        let Some(mut conds) = conditions(scope, kind, &mut args) else {
            return Ok(NetTotals::default());
        };
        args.push(SqlValue::Integer(since_ms));
        conds.push(format!("ts_ms >= ?{}", args.len()));
        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(bytes_up), 0), COALESCE(SUM(bytes_down), 0),
                    COALESCE(SUM(cost_usd), 0) FROM net_log WHERE {}",
            conds.join(" AND ")
        );
        Ok(self.conn().query_row(&sql, params_from_iter(args), |r| {
            Ok(NetTotals {
                today_rows: u32::try_from(r.get::<_, i64>(0)?.max(0)).unwrap_or(u32::MAX),
                today_up: to_u64(r.get(1)?),
                today_down: to_u64(r.get(2)?),
                today_cost_usd: r.get(3)?,
            })
        })?)
    }

    /// Deletes rows older than [`KEEP_NET_DAYS`]. Returns how many went.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn prune_net_log(&self, now_ms: i64) -> Result<usize, StoreError> {
        Ok(self.conn().execute(
            "DELETE FROM net_log WHERE ts_ms < ?1",
            [now_ms - KEEP_NET_DAYS * DAY_MS],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: NetKind, ts_ms: i64, bot: Option<&str>, person: Option<&str>) -> NetRecord {
        NetRecord {
            who: bot.unwrap_or("oxbot").to_owned(),
            bot: bot.map(str::to_owned),
            person: person.map(str::to_owned),
            host: "example.com".into(),
            label: "read 1 page".into(),
            bytes_up: 10,
            bytes_down: 100,
            ..NetRecord::new(kind, ts_ms)
        }
    }

    fn ids(rows: &[NetRecord]) -> Vec<i64> {
        rows.iter().map(|r| r.ts_ms).collect()
    }

    /// Far enough apart that rows don't add up.
    const APART: i64 = MERGE_MS + 1;

    #[test]
    fn rows_come_back_newest_first_with_their_detail() {
        let store = Store::open_in_memory().unwrap();
        let mut ai = row(NetKind::Ai, 2 * APART, Some("scout"), Some("p1"));
        ai.cost_usd = Some(0.25);
        ai.detail.swapped = BTreeMap::from([("email".to_owned(), 2), ("person".to_owned(), 1)]);
        ai.detail.outcome = "ok".into();
        store.add_net(&ai).unwrap();
        store
            .add_net(&row(NetKind::Website, APART, Some("scout"), None))
            .unwrap();
        let (rows, more) = store.net_log(&NetScope::All, None, None, 10).unwrap();
        assert!(!more);
        assert_eq!(ids(&rows), [2 * APART, APART]);
        assert_eq!(rows[0].kind, NetKind::Ai);
        assert_eq!(rows[0].cost_usd, Some(0.25));
        assert_eq!(rows[0].detail.swapped["email"], 2);
        assert_eq!(rows[0].detail.count, 1);
        assert_eq!(rows[1].bytes_down, 100);
    }

    #[test]
    fn repeats_add_up_in_one_row_and_a_later_one_starts_another() {
        let store = Store::open_in_memory().unwrap();
        let ask = |ts: i64, outcome: &str, emails: u32| {
            let mut r = row(NetKind::Ai, ts, Some("scout"), Some("p1"));
            r.host = AI_HOST.into();
            r.cost_usd = Some(0.01);
            r.detail.ms = 1_000;
            r.detail.outcome = outcome.into();
            if emails > 0 {
                r.detail.swapped = BTreeMap::from([("email".to_owned(), emails)]);
            }
            r
        };
        let first = store.add_net(&ask(10_000, "ok", 1)).unwrap();
        assert_eq!(
            store
                .add_net(&ask(20_000, "the model was busy", 2))
                .unwrap(),
            first
        );
        assert_eq!(store.add_net(&ask(30_000, "ok", 0)).unwrap(), first);
        // Started before the row did (they overlapped) but noted after:
        // the same row, which now starts with it.
        assert_eq!(store.add_net(&ask(9_000, "ok", 0)).unwrap(), first);
        // Another bot, or later than a while after: rows of their own.
        store
            .add_net(&{
                let mut r = ask(31_000, "ok", 0);
                r.bot = Some("chef".into());
                r
            })
            .unwrap();
        let later = store.add_net(&ask(31_000 + APART, "ok", 0)).unwrap();
        assert_ne!(later, first);
        let (rows, _) = store.net_log(&NetScope::All, None, None, 10).unwrap();
        assert_eq!(rows.len(), 3);
        let one = rows.iter().find(|r| r.id == first).unwrap();
        assert_eq!(one.ts_ms, 9_000, "the row starts with its earliest");
        assert_eq!(one.detail.count, 4);
        assert_eq!(one.detail.ms, 4_000);
        assert_eq!(one.detail.swapped["email"], 3);
        assert_eq!(
            one.detail.outcome, "the model was busy",
            "the one that didn't go well"
        );
        assert_eq!((one.bytes_up, one.bytes_down), (40, 400));
        assert!((one.cost_usd.unwrap() - 0.04).abs() < 1e-9);
        // Pages of a site add up too.
        let visit = |ts: i64, pages: u32| {
            let mut r = row(NetKind::Website, ts, Some("scout"), None);
            r.host = "mail.google.com".into();
            r.detail.pages = Some(pages);
            r
        };
        let site = store.add_net(&visit(100 * APART, 2)).unwrap();
        assert_eq!(store.add_net(&visit(100 * APART + 5_000, 3)).unwrap(), site);
        let (rows, _) = store
            .net_log(&NetScope::All, Some(NetKind::Website), None, 10)
            .unwrap();
        let s = rows.iter().find(|r| r.id == site).unwrap();
        assert_eq!((s.detail.count, s.detail.pages), (2, Some(5)));
        assert_eq!(s.label, "read 5 pages");
    }

    #[test]
    fn pages_go_back_by_time_and_say_when_more_are_left() {
        let store = Store::open_in_memory().unwrap();
        for n in 1..=5 {
            store
                .add_net(&row(NetKind::Website, n * APART, Some("b"), None))
                .unwrap();
        }
        let (rows, more) = store.net_log(&NetScope::All, None, None, 2).unwrap();
        assert_eq!(ids(&rows), [5 * APART, 4 * APART]);
        assert!(more);
        let (rows, more) = store
            .net_log(&NetScope::All, None, Some(4 * APART), 2)
            .unwrap();
        assert_eq!(ids(&rows), [3 * APART, 2 * APART]);
        assert!(more);
        let (rows, more) = store
            .net_log(&NetScope::All, None, Some(2 * APART), 2)
            .unwrap();
        assert_eq!(ids(&rows), [APART]);
        assert!(!more);
        let (rows, _) = store
            .net_log(&NetScope::All, Some(NetKind::Ai), None, 10)
            .unwrap();
        assert_eq!(rows, Vec::<NetRecord>::new());
    }

    #[test]
    fn a_person_sees_their_bots_and_their_questions_only() {
        let store = Store::open_in_memory().unwrap();
        // Theirs: their bot's visit, their bot's question for anyone, a
        // question for them by a shared bot.
        store
            .add_net(&row(NetKind::Website, APART, Some("mine"), None))
            .unwrap();
        store
            .add_net(&row(NetKind::Ai, 2 * APART, Some("mine"), Some("other")))
            .unwrap();
        store
            .add_net(&row(NetKind::Ai, 3 * APART, Some("shared"), Some("me")))
            .unwrap();
        // Not theirs: a shared bot's visit, someone else's question.
        store
            .add_net(&row(
                NetKind::Website,
                5 * APART,
                Some("shared"),
                Some("me"),
            ))
            .unwrap();
        store
            .add_net(&row(NetKind::Ai, 6 * APART, Some("shared"), Some("other")))
            .unwrap();
        let me = NetScope::Person {
            id: "me".into(),
            bots: vec!["mine".into()],
        };
        let (rows, _) = store.net_log(&me, None, None, 100).unwrap();
        assert_eq!(ids(&rows), [3 * APART, 2 * APART, APART]);
        let totals = store.net_totals(&me, None, 0).unwrap();
        assert_eq!(totals.today_rows, 3);
        assert_eq!(totals.today_up, 30);
        let bare = NetScope::Person {
            id: "me".into(),
            bots: Vec::new(),
        };
        let (rows, _) = store.net_log(&bare, None, None, 100).unwrap();
        assert_eq!(ids(&rows), [3 * APART]);
        let (rows, more) = store.net_log(&NetScope::Nothing, None, None, 100).unwrap();
        assert!(rows.is_empty() && !more);
        assert_eq!(
            store.net_totals(&NetScope::Nothing, None, 0).unwrap(),
            NetTotals::default()
        );
        let (all, _) = store.net_log(&NetScope::All, None, None, 100).unwrap();
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn questions_to_the_ai_never_name_the_model_and_relay_chat_calls_arent_counted_twice() {
        use oxbot_loop::store::LoopStore as _;
        let store = Store::open_in_memory().unwrap();
        store.note_ai(&AiExchange {
            ts_ms: 5,
            bot: "scout".into(),
            person: Some("p1".into()),
            model: "deepseek/v4".into(),
            cost_usd: 0.01,
            tokens_in: 900,
            tokens_out: 40,
            ms: 1_200,
            outcome: "rate_limited".into(),
            bytes_up: 4_000,
            bytes_down: 800,
            swapped: BTreeMap::from([("email".to_owned(), 1)]),
        });
        // The relay's own chat steps are metered too, but noted above.
        let chat = CallRecord {
            ts_ms: 6,
            bot: "scout".into(),
            model: "a/b".into(),
            outcome: "ok".into(),
            kind: CallKind::Chat,
            ..CallRecord::default()
        };
        store.record_call(&chat).unwrap();
        // A helper's page question isn't: it's noted here (for no one: a
        // row of its own).
        store
            .record_call(&CallRecord {
                ts_ms: 7,
                kind: CallKind::PageQuestion,
                ..chat
            })
            .unwrap();
        let (rows, _) = store.net_log(&NetScope::All, None, None, 10).unwrap();
        assert_eq!(rows.len(), 2);
        let (helper, relayed) = (&rows[0], &rows[1]);
        assert_eq!(helper.ts_ms, 7);
        assert_eq!(helper.label, ASKED_AI);
        assert_eq!(helper.detail.outcome, "ok");
        assert_eq!(relayed.kind, NetKind::Ai);
        assert_eq!(relayed.host, AI_HOST);
        assert_eq!(relayed.label, ASKED_AI);
        assert_eq!((relayed.bytes_up, relayed.bytes_down), (4_000, 800));
        assert_eq!(relayed.cost_usd, Some(0.01));
        assert_eq!(relayed.detail.outcome, "the model was busy");
        assert_eq!(relayed.detail.swapped["email"], 1);
        assert_eq!(
            (relayed.detail.model.as_deref(), relayed.detail.tokens_in),
            (None, None)
        );
        assert_eq!(relayed.person.as_deref(), Some("p1"));
    }

    #[test]
    fn totals_count_today_only() {
        let store = Store::open_in_memory().unwrap();
        let today = 10 * APART;
        let mut old = row(NetKind::Ai, today - 2 * APART, Some("b"), None);
        old.cost_usd = Some(1.0);
        store.add_net(&old).unwrap();
        let mut new = row(NetKind::Ai, today + 1, Some("b"), None);
        new.cost_usd = Some(0.5);
        store.add_net(&new).unwrap();
        store
            .add_net(&row(NetKind::Website, today + 2, Some("b"), None))
            .unwrap();
        let t = store.net_totals(&NetScope::All, None, today).unwrap();
        assert_eq!((t.today_rows, t.today_up, t.today_down), (2, 20, 200));
        assert!((t.today_cost_usd - 0.5).abs() < 1e-9);
        let t = store
            .net_totals(&NetScope::All, Some(NetKind::Website), today)
            .unwrap();
        assert_eq!(t.today_rows, 1);
    }

    #[test]
    fn devices_and_oxbots_own_calls_arent_kept_and_old_rows_go() {
        let store = Store::open_in_memory().unwrap();
        let now = 100 * DAY_MS;
        assert_eq!(
            store
                .add_net(&row(NetKind::Device, now, None, Some("me")))
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .add_net(&row(NetKind::Oxbot, now, None, None))
                .unwrap(),
            0
        );
        store
            .add_net(&row(
                NetKind::Website,
                now - (KEEP_NET_DAYS + 1) * DAY_MS,
                Some("b"),
                None,
            ))
            .unwrap();
        store
            .add_net(&row(NetKind::Website, now - DAY_MS, Some("b"), None))
            .unwrap();
        assert_eq!(store.prune_net_log(now).unwrap(), 1);
        let (rows, _) = store.net_log(&NetScope::All, None, None, 10).unwrap();
        assert_eq!(ids(&rows), [now - DAY_MS]);
    }
}
