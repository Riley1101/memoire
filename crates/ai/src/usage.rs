//! What AI costs: every model call is counted here, and kept in
//! `~/.memorie/usage.db` for Settings to add up. No words are kept, only when,
//! for which job, by which model, how many tokens and what OpenRouter charged.
//!
//! The charge is OpenRouter's own figure, never one worked out from a price
//! list. `adk-model` fills in a missing one from its catalog; that guess is
//! told apart by having none of OpenRouter's other billing fields, and is left
//! as unknown. With a provider key of the writer's own (BYOK) the provider's
//! charge is added to OpenRouter's fee; on other calls it is the same money
//! said twice.
//!
//! Claude Code and OpenAI Codex give no charge: under a plan there is none, so
//! those calls are kept by a model name starting [`PLAN`] or [`CODEX_PLAN`] and
//! counted as `planned`. With an API key of the writer's own the charge is
//! Anthropic's or OpenAI's to say, and is unknown.
//!
//! A [`Call`] is opened before a request goes out. If it is dropped before
//! anything was reported (the writer stopped it, or the connection broke) it
//! still counts, with an unknown cost, since the provider may bill it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adk_rust::futures::StreamExt;
use adk_rust::prelude::{Llm, LlmRequest, Result as AdkResult};
use adk_rust::{LlmResponseStream, SessionId, UsageMetadata, async_trait};
use rusqlite::{Connection, Row, params};
use serde_json::Value;

use crate::error::AiError;
use crate::event::Usage;
use crate::mode::Mode;

const SUMS: &str = "COUNT(*), COALESCE(SUM(input), 0), COALESCE(SUM(output), 0), \
                    COALESCE(SUM(cached), 0), COALESCE(SUM(reasoning), 0), TOTAL(cost), \
                    COALESCE(SUM(cost IS NULL), 0), \
                    COALESCE(SUM(model LIKE 'claude-plan/%' \
                    OR model LIKE 'codex-plan/%'), 0)";

pub const PLAN: &str = "claude-plan/";
pub const CODEX_PLAN: &str = "codex-plan/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Read(Mode),
    Draft,
    Check,
}

impl Job {
    fn key(self) -> &'static str {
        match self {
            Self::Read(mode) => mode.key(),
            Self::Draft => "codex_draft",
            Self::Check => "codex_check",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Mode::ALL
            .into_iter()
            .map(Self::Read)
            .chain([Self::Draft, Self::Check])
            .find(|job| job.key() == key)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobUsage {
    pub job: Job,
    pub runs: u64,
    pub usage: Usage,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    pub today: Usage,
    pub month: Usage,
    pub all: Usage,
    pub jobs: Vec<JobUsage>,
    pub models: Vec<(String, Usage)>,
}

impl Summary {
    pub fn paid(&self) -> bool {
        self.all.calls > self.all.planned
    }
}

pub struct UsageStore {
    conn: Mutex<Connection>,
}

fn count(row: &Row<'_>, at: usize) -> rusqlite::Result<u64> {
    Ok(u64::try_from(row.get::<_, i64>(at)?).unwrap_or_default())
}

fn sums(row: &Row<'_>, from: usize) -> rusqlite::Result<Usage> {
    Ok(Usage {
        calls: count(row, from)?,
        input: count(row, from + 1)?,
        output: count(row, from + 2)?,
        cached: count(row, from + 3)?,
        reasoning: count(row, from + 4)?,
        cost: row.get(from + 5)?,
        unpriced: count(row, from + 6)?,
        planned: count(row, from + 7)?,
    })
}

fn stored(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl UsageStore {
    pub fn open(path: &Path) -> Result<Self, AiError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(500))?;
        Self::with(conn)
    }

    pub fn in_memory() -> Result<Self, AiError> {
        Self::with(Connection::open_in_memory()?)
    }

    pub fn default_path() -> Option<PathBuf> {
        memoire_core::paths::config_path()
            .ok()
            .and_then(|config| Some(config.parent()?.join("usage.db")))
    }

    pub fn open_default() -> Option<Arc<Self>> {
        match Self::open(&Self::default_path()?) {
            Ok(store) => Some(Arc::new(store)),
            Err(error) => {
                eprintln!("AI usage can't be kept: {error}");
                None
            }
        }
    }

    fn with(conn: Connection) -> Result<Self, AiError> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS calls (
                 at INTEGER NOT NULL,
                 run TEXT NOT NULL,
                 job TEXT NOT NULL,
                 model TEXT NOT NULL,
                 input INTEGER NOT NULL,
                 output INTEGER NOT NULL,
                 cached INTEGER NOT NULL,
                 reasoning INTEGER NOT NULL,
                 cost REAL
             );
             CREATE INDEX IF NOT EXISTS calls_at ON calls (at);",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, at: i64, run: &str, job: Job, model: &str, call: &Usage) -> Result<(), AiError> {
        self.conn().execute(
            "INSERT INTO calls (at, run, job, model, input, output, cached, reasoning, cost)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                at,
                run,
                job.key(),
                model,
                stored(call.input),
                stored(call.output),
                stored(call.cached),
                stored(call.reasoning),
                (call.unpriced == 0).then_some(call.cost),
            ],
        )?;
        Ok(())
    }

    pub fn summary(&self, day_start: i64, month_start: i64) -> Result<Summary, AiError> {
        let conn = self.conn();
        let since = |from: i64| {
            conn.query_row(
                &format!("SELECT {SUMS} FROM calls WHERE at >= ?1"),
                [from],
                |row| sums(row, 0),
            )
        };
        let mut by_job = conn.prepare(&format!(
            "SELECT job, COUNT(DISTINCT run), {SUMS} FROM calls WHERE at >= ?1
             GROUP BY job ORDER BY TOTAL(cost) DESC, job"
        ))?;
        let jobs = by_job
            .query_map([month_start], |row| {
                let key: String = row.get(0)?;
                Ok((key, count(row, 1)?, sums(row, 2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|(key, runs, usage)| {
                let job = Job::from_key(&key)?;
                Some(JobUsage { job, runs, usage })
            })
            .collect();
        let mut by_model = conn.prepare(&format!(
            "SELECT model, {SUMS} FROM calls WHERE at >= ?1
             GROUP BY model ORDER BY TOTAL(cost) DESC, model"
        ))?;
        let models = by_model
            .query_map([month_start], |row| Ok((row.get(0)?, sums(row, 1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Summary {
            today: since(day_start)?,
            month: since(month_start)?,
            all: since(i64::MIN)?,
            jobs,
            models,
        })
    }

    pub fn clear(&self) -> Result<(), AiError> {
        self.conn().execute("DELETE FROM calls", [])?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Meter {
    job: Job,
    run: Arc<str>,
    total: Arc<Mutex<Usage>>,
    store: Option<Arc<UsageStore>>,
}

impl Meter {
    pub fn new(job: Job, store: Option<Arc<UsageStore>>) -> Self {
        Self {
            job,
            run: SessionId::generate().to_string().into(),
            total: Arc::default(),
            store,
        }
    }

    pub fn total(&self) -> Usage {
        *self.total.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn call(&self, model: &str) -> Call {
        Call {
            meter: self.clone(),
            model: model.to_string(),
            settled: false,
        }
    }

    fn record(&self, model: &str, call: Usage) {
        *self.total.lock().unwrap_or_else(PoisonError::into_inner) += call;
        let Some(store) = &self.store else { return };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let at = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
        if let Err(error) = store.add(at, &self.run, self.job, model, &call) {
            eprintln!("Couldn't keep what an AI request used: {error}");
        }
    }
}

pub(crate) struct Call {
    meter: Meter,
    model: String,
    settled: bool,
}

impl Call {
    pub fn report(&mut self, usage: Usage) {
        if !std::mem::replace(&mut self.settled, true) {
            self.meter.record(&self.model, usage);
        }
    }

    pub fn not_billed(&mut self) {
        self.settled = true;
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.report(
            if [PLAN, CODEX_PLAN]
                .iter()
                .any(|plan| self.model.starts_with(plan))
            {
                Usage::planned_call()
            } else {
                Usage::call(None)
            },
        );
    }
}

fn charge(cost: Option<f64>, byok: bool, details: Option<&Value>) -> Option<f64> {
    let cost = cost.filter(|cost| cost.is_finite() && *cost >= 0.)?;
    if !byok {
        return Some(cost);
    }
    let upstream = details?.get("upstream_inference_cost")?.as_f64()?;
    Some(cost + upstream)
}

pub(crate) fn from_answer(usage: &Value) -> Usage {
    let n = |path: &str| usage.pointer(path).and_then(Value::as_u64).unwrap_or(0);
    let byok = usage["is_byok"].as_bool().unwrap_or(false);
    let cost = charge(usage["cost"].as_f64(), byok, usage.get("cost_details"));
    Usage {
        input: n("/prompt_tokens"),
        output: n("/completion_tokens"),
        cached: n("/prompt_tokens_details/cached_tokens"),
        reasoning: n("/completion_tokens_details/reasoning_tokens"),
        ..Usage::call(cost)
    }
}

fn from_metadata(usage: &UsageMetadata) -> Usage {
    let n = |count: i32| u64::try_from(count).unwrap_or_default();
    let details = usage
        .provider_usage
        .as_ref()
        .and_then(|usage| usage.get("cost_details"));
    let charged = usage.is_byok.is_some() || details.is_some();
    let cost = usage.cost.filter(|_| charged);
    Usage {
        input: n(usage.prompt_token_count),
        output: n(usage.candidates_token_count),
        cached: n(usage.cache_read_input_token_count.unwrap_or(0)),
        reasoning: n(usage.thinking_token_count.unwrap_or(0)),
        ..Usage::call(charge(cost, usage.is_byok.unwrap_or(false), details))
    }
}

pub(crate) struct Metered {
    pub model: Arc<dyn Llm>,
    pub meter: Meter,
}

#[async_trait]
impl Llm for Metered {
    fn name(&self) -> &str {
        self.model.name()
    }

    async fn generate_content(
        &self,
        request: LlmRequest,
        stream: bool,
    ) -> AdkResult<LlmResponseStream> {
        let mut call = self.meter.call(self.model.name());
        let answer = match self.model.generate_content(request, stream).await {
            Ok(answer) => answer,
            Err(error) => {
                match error.usage_metadata() {
                    Some(usage) => call.report(from_metadata(&usage)),
                    None => call.not_billed(),
                }
                return Err(error);
            }
        };
        Ok(Box::pin(answer.map(move |response| {
            let usage = match &response {
                Ok(response) => response.usage_metadata.clone(),
                Err(error) => error.usage_metadata(),
            };
            if let Some(usage) = usage {
                call.report(from_metadata(&usage));
            }
            response
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn used(input: u64, cost: Option<f64>) -> Usage {
        Usage {
            input,
            output: 10,
            ..Usage::call(cost)
        }
    }

    #[test]
    fn a_summary_adds_up_by_day_month_job_and_model() {
        let store = UsageStore::in_memory().unwrap();
        let story = Job::Read(Mode::Story);
        store
            .add(5, "old", Job::Check, "a", &used(1, Some(1.)))
            .unwrap();
        store
            .add(15, "one", story, "a", &used(100, Some(0.25)))
            .unwrap();
        store
            .add(25, "one", story, "b", &used(200, Some(0.5)))
            .unwrap();
        store
            .add(26, "two", Job::Draft, "a", &used(300, None))
            .unwrap();

        let summary = store.summary(20, 10).unwrap();
        assert_eq!((summary.today.calls, summary.today.input), (2, 500));
        assert_eq!((summary.month.cost, summary.month.unpriced), (0.75, 1));
        assert!((summary.all.cost - 1.75).abs() < 1e-9);
        let jobs: Vec<_> = summary.jobs.iter().map(|j| (j.job, j.runs)).collect();
        assert_eq!(jobs, [(story, 1), (Job::Draft, 1)]);
        let models: Vec<_> = summary
            .models
            .iter()
            .map(|(m, u)| (m.as_str(), u.cost))
            .collect();
        assert_eq!(models, [("b", 0.5), ("a", 0.25)]);

        store.clear().unwrap();
        assert_eq!(store.summary(20, 10).unwrap(), Summary::default());
    }

    #[test]
    fn every_job_is_read_back_from_its_key() {
        let jobs = Mode::ALL.into_iter().map(Job::Read);
        for job in jobs.chain([Job::Draft, Job::Check]) {
            assert_eq!(Job::from_key(job.key()), Some(job));
        }
    }

    #[test]
    fn the_providers_charge_is_added_only_with_the_writers_own_key() {
        let answer = |byok: bool| {
            from_answer(&json!({
                "prompt_tokens": 90, "completion_tokens": 10, "cost": 0.25,
                "is_byok": byok,
                "cost_details": { "upstream_inference_cost": 0.5 },
                "prompt_tokens_details": { "cached_tokens": 40 },
            }))
        };
        assert_eq!((answer(false).cost, answer(true).cost), (0.25, 0.75));
        assert_eq!((answer(false).tokens(), answer(false).cached), (100, 40));
        let free = from_answer(&json!({ "prompt_tokens": 1, "cost": 0 }));
        assert_eq!((free.cost, free.unpriced), (0., 0));
        assert_eq!(from_answer(&Value::Null).unpriced, 1);
    }

    #[test]
    fn a_price_from_a_catalog_is_not_a_charge() {
        let mut usage = UsageMetadata {
            prompt_token_count: 5,
            cost: Some(0.5),
            ..Default::default()
        };
        assert_eq!(from_metadata(&usage).unpriced, 1);
        usage.is_byok = Some(false);
        assert_eq!(
            (from_metadata(&usage).cost, from_metadata(&usage).unpriced),
            (0.5, 0)
        );
    }

    #[test]
    fn a_call_cut_short_counts_and_one_refused_does_not() {
        let meter = Meter::new(Job::Draft, None);
        meter.call("a").not_billed();
        assert_eq!(meter.total(), Usage::default());
        drop(meter.call("a"));
        assert_eq!((meter.total().calls, meter.total().unpriced), (1, 1));
        let mut call = meter.call("a");
        call.report(used(5, Some(0.5)));
        call.report(used(5, Some(0.5)));
        drop(call);
        assert_eq!((meter.total().calls, meter.total().cost), (2, 0.5));
    }
}
