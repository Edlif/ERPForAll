// SPDX-License-Identifier: MIT OR Apache-2.0
//! Email campaigns run by ordinary campaign operators and emails of single documents, with the real
//! policy, queue and outbox and a relay that the test switches.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration fixtures and assertions"
)]

#[allow(dead_code, reason = "only the users are needed here")]
#[path = "support/report_access.rs"]
mod report_access;
#[path = "support/report_frame.rs"]
mod report_frame;

use std::path::Path;
use std::sync::{Arc, Mutex};

use erp_addon_mail::outgoing::{
    Delivery, Envelope, PreparedSender, Transport, TransportService, own_delivery_status,
    queue_notifications,
};
use erp_addon_mail::{Body, PostRequest, Posted};
use erp_modules::{AddonIndex, InitOptions, ModuleName, ModuleSystem};
use erp_orm::jobs::{JobRunner, StepArgs, StepOutcome};
use erp_orm::{
    BeginOptions, Command, Context, GenerationAttachment, Orm, Records, SUPERUSER_ID, UserId,
};
use erp_sdk::{BoxFuture, Cell, DateTime, Error, RawVals, RecId, Result, Transaction, Value};
use erp_testkit::{TemplateDb, TestDb};
use serde_json::json;

#[derive(Clone, Copy)]
enum Mode {
    Unconfigured,
    Refuse,
    Busy,
    Silent,
    Accept,
}

struct Relay {
    mode: Mutex<Mode>,
    sent: Arc<Mutex<Vec<Envelope>>>,
}

impl Transport for Relay {
    fn prepare<'a>(
        &'a self,
        tx: &'a mut Transaction,
        company: i64,
    ) -> BoxFuture<'a, Result<Box<dyn PreparedSender>>> {
        Box::pin(async move {
            assert_eq!(tx.env().company_id()?, Some(company));
            let mode = *self.mode.lock().unwrap();
            if matches!(mode, Mode::Unconfigured) {
                return Err(Error::validation("No relay for this company."));
            }
            Ok(Box::new(Sender(mode, Arc::clone(&self.sent))) as Box<dyn PreparedSender>)
        })
    }
}

struct Sender(Mode, Arc<Mutex<Vec<Envelope>>>);

impl PreparedSender for Sender {
    fn send(self: Box<Self>, email: Envelope) -> BoxFuture<'static, Delivery> {
        Box::pin(async move {
            match self.0 {
                Mode::Refuse => Delivery::Permanent("The relay refused the sender address."),
                Mode::Busy => Delivery::Temporary("The mailbox is busy."),
                Mode::Silent => Delivery::Uncertain("The relay did not answer."),
                Mode::Accept | Mode::Unconfigured => {
                    self.1.lock().unwrap().push(email);
                    Delivery::Accepted
                }
            }
        })
    }
}

/// A company with two campaign operators and a website account. The administrator works in a
/// second company as well.
struct World {
    db: TestDb,
    orm: Orm,
    relay: Arc<Relay>,
    company: i64,
    second: i64,
    admin: i64,
    author: i64,
    colleague: i64,
    website: i64,
}

fn system(pool: erp_testkit::deadpool_postgres::Pool) -> ModuleSystem {
    let linked = [
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_mail::ADDON,
        &erp_addon_utm::ADDON,
        &erp_addon_sales_team::ADDON,
        &erp_addon_link_tracker::ADDON,
        &erp_addon_mass_mailing::ADDON,
    ];
    let addons = std::env::var_os("ERP_TEST_ADDONS_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons"))
        .canonicalize()
        .unwrap();
    let mut index = AddonIndex::new(true);
    for addon in linked {
        index.add_dev_path(addons.join(addon.name));
    }
    let identities = index
        .discover_entries()
        .unwrap()
        .into_iter()
        .map(|(name, entry)| {
            let snapshot = erp_modules::artifact_identity::ArtifactSnapshot::capture(
                name.as_str(),
                Path::new(entry.source_location()),
            )
            .unwrap();
            (name, snapshot.digest().to_owned())
        })
        .collect();
    ModuleSystem::builder(pool, index)
        .native_artifact_identities(identities)
        .view_types(erp_addon_web::view_type_contributions())
        .require_core_tables(erp_security::auth::core_tables())
        .require_core_tables(erp_addon_base::partner_hierarchy::core_tables())
        .code(linked)
        .build()
        .unwrap()
}

impl World {
    async fn new() -> Self {
        let db = TemplateDb::clone_or_init("erp-suite-sale:mass_mailing:v1", |pool| async move {
            let system = system(pool);
            let initialized = Box::pin(system.initialize(InitOptions::new()))
                .await
                .map_err(|e| e.to_string())?;
            assert!(initialized.post_commit.is_clean());
            let installed = Box::pin(system.button_immediate_install(
                &system.system_env(Context::new()),
                &[ModuleName::new("mass_mailing").unwrap()],
            ))
            .await
            .map_err(|e| e.to_string())?;
            assert!(
                installed.post_commit.is_clean(),
                "{:?}",
                installed.post_commit
            );
            Ok::<(), String>(())
        })
        .await
        .unwrap();
        let installed = Box::pin(system(db.pool().clone()).load())
            .await
            .unwrap()
            .orm;
        let mut tx = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let company = number(&mut tx, "SELECT min(id)::bigint FROM res_company", 0).await;
        let admin = report_access::admin(&mut tx, company).await;
        let currency = number(
            &mut tx,
            "SELECT currency_id::bigint FROM res_company WHERE id=$1::bigint",
            company,
        )
        .await;
        let second = create(
            &mut tx,
            "res.company",
            vec![vals(&[
                ("name", Cell::Str("Second company".into())),
                ("currency_id", Cell::Id(currency)),
            ])],
        )
        .await[0];
        open(&tx, "res.users", admin)
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "company_ids",
                    [Command::link(RecId::from_real(second).unwrap())],
                ),
            )
            .await
            .unwrap();
        let marketer = [("mass_mailing", "group_marketer")];
        let author = report_access::user(&mut tx, "author", company, &marketer).await;
        let colleague = report_access::user(&mut tx, "colleague", company, &marketer).await;
        let intake = [("mass_mailing", "group_subscribe")];
        let website = report_access::user(&mut tx, "website", company, &intake).await;
        tx.commit().await.unwrap();
        drop(tx);

        let registry = Arc::clone(installed.registry());
        let relay = Arc::new(Relay {
            mode: Mutex::new(Mode::Unconfigured),
            sent: Arc::default(),
        });
        let published = installed
            .env(SUPERUSER_ID, Context::new())
            .generation_attachment::<erp_views::PublishedViewTypes>()
            .unwrap();
        let orm = report_access::policy_orm(&db, &installed)
            .await
            .rebuild(Arc::clone(&registry))
            .impersonate_capability(&erp_security::principal::PRINCIPAL_IMPERSONATE)
            .generation_attachment(GenerationAttachment::new(Arc::clone(&registry), published))
            .generation_attachment(GenerationAttachment::new(
                Arc::clone(&registry),
                Arc::new(erp_sdk::PublicOrigin("https://erp.example.test".into())),
            ))
            .generation_attachment(GenerationAttachment::new(
                Arc::clone(&registry),
                Arc::new(TransportService(Arc::clone(&relay) as Arc<dyn Transport>)),
            ))
            .build()
            .unwrap();
        Self {
            db,
            orm,
            relay,
            company,
            second,
            admin,
            author,
            colleague,
            website,
        }
    }

    async fn begin(&self, user: i64) -> Transaction {
        erp_testkit::begin_audited_fixture_with(
            &self.orm,
            BeginOptions::new(UserId::new(user).unwrap())
                .context(Context::new().with_company_id(self.company)),
        )
        .await
        .unwrap()
    }

    /// One button of the campaign form, in the user's own transaction.
    async fn press(&self, user: i64, campaign: i64, button: &'static str) -> Result<()> {
        let mut tx = self.begin(user).await;
        let row = open(&tx, "mailing.mailing", campaign);
        row.call::<(), ()>(&mut tx, button, ()).await?;
        tx.commit().await
    }

    #[track_caller]
    fn relay(&self, mode: Mode) {
        *self.relay.mode.lock().unwrap() = mode;
    }

    fn sent(&self) -> Vec<Envelope> {
        std::mem::take(&mut *self.relay.sent.lock().unwrap())
    }

    /// The administrator with `companies` selected, the current one first.
    async fn office(&self, companies: &[i64]) -> Transaction {
        let selected = Value::list(companies.iter().map(|id| Value::Int(*id)));
        erp_testkit::begin_audited_fixture_with(
            &self.orm,
            BeginOptions::new(UserId::new(self.admin).unwrap())
                .context(Context::from_pairs([("allowed_company_ids", selected)])),
        )
        .await
        .unwrap()
    }

    async fn customer(&self, company: i64) -> i64 {
        let mut tx = self.office(&[company]).await;
        let contact = create(
            &mut tx,
            "res.partner",
            vec![vals(&[
                ("name", Cell::Str("Customer".into())),
                ("company_id", Cell::Id(company)),
            ])],
        )
        .await[0];
        tx.commit().await.unwrap();
        contact
    }

    /// Email a contact from its chatter while the first company is current.
    /// Returns the delivery.
    async fn email(&self, contact: i64, subject: &str) -> i64 {
        self.email_text(contact, subject, "See our offer.").await
    }

    async fn email_text(&self, contact: i64, subject: &str, body: &str) -> i64 {
        let mut tx = self.office(&[self.company, self.second]).await;
        let draft = create(
            &mut tx,
            "mail.external.compose",
            vec![vals(&[
                ("model", Cell::Str("res.partner".into())),
                ("res_id", Cell::Id(contact)),
                ("email_to", Cell::Str("customer@example.test".into())),
                ("subject", Cell::Str(subject.into())),
                ("body", Cell::Str(body.into())),
            ])],
        )
        .await[0];
        open(&tx, "mail.external.compose", draft)
            .call::<(), Value>(&mut tx, "action_send_email", ())
            .await
            .unwrap();
        let id = number(&mut tx, "SELECT max(id)::bigint FROM mail_outgoing", 0).await;
        tx.commit().await.unwrap();
        id
    }

    /// The state of a delivery and the open notes on `contact`: assignee, summary and note.
    async fn told(&self, delivery: i64, contact: i64) -> (String, Vec<(i64, String, String)>) {
        let mut tx = self.begin(self.author).await;
        let state = tx
            .query(
                "SELECT state::text FROM mail_outgoing WHERE id=$1::bigint",
                &[&delivery],
            )
            .await
            .unwrap()[0]
            .get(0);
        let notes = tx
            .query(
                "SELECT user_id::bigint,summary::text,note::text FROM mail_activity
                  WHERE res_model='res.partner' AND res_id=$1::bigint AND active ORDER BY id",
                &[&contact],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| (row.get(0), row.get(1), row.get(2)))
            .collect();
        tx.rollback().await.unwrap();
        (state, notes)
    }

    /// Post `body` on a contact as the author and hand its receipts for `partners` to the queue,
    /// as the server's fan-out does. Returns the message and the receipts.
    async fn post(&self, contact: i64, body: &str, partners: &[i64]) -> (i64, Vec<i64>) {
        let mut tx = self.begin(self.author).await;
        let mut post = PostRequest::new(Body::Text(body.into()));
        post.partner_ids = partners.to_vec();
        let posted: Posted = open(&tx, "res.partner", contact)
            .call(&mut tx, "message_post", (post,))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        (
            posted.message_id,
            self.receipts(posted.message_id, partners).await,
        )
    }

    async fn receipts(&self, message: i64, partners: &[i64]) -> Vec<i64> {
        let mut tx = self.server().await;
        let receipts: Vec<i64> = tx
            .query(
                "INSERT INTO mail_notification(message_id,partner_id,transport,state)
                 SELECT $1::bigint,p,'email','pending' FROM unnest($2::bigint[]) p RETURNING id::bigint",
                &[&message, &partners],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        queue_notifications(&mut tx, &receipts).await.unwrap();
        tx.commit().await.unwrap();
        receipts
    }

    async fn server(&self) -> Transaction {
        erp_testkit::begin_audited_fixture(&self.orm, SUPERUSER_ID)
            .await
            .unwrap()
    }

    async fn sql(&self, sql: &str) {
        let mut tx = self.server().await;
        tx.batch(sql).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn contact_of(&self, user: i64, email: &str) -> i64 {
        self.sql(&format!(
            "UPDATE res_partner SET email='{email}' WHERE id=(SELECT partner_id FROM res_users WHERE id={user})"
        ))
        .await;
        self.count(
            "SELECT partner_id::bigint FROM res_users WHERE id=$1::bigint",
            user,
        )
        .await
    }

    /// The state of a receipt, and the state and refusal of its email.
    async fn receipt(&self, id: i64) -> (String, Option<String>, Option<String>) {
        let mut tx = self.begin(self.author).await;
        let rows = tx
            .query(
                "SELECT n.state::text,o.state::text,o.last_error::text FROM mail_notification n
                   LEFT JOIN mail_outgoing o ON o.notification_id=n.id WHERE n.id=$1::bigint",
                &[&id],
            )
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        (rows[0].get(0), rows[0].get(1), rows[0].get(2))
    }

    fn runner(&self) -> JobRunner {
        JobRunner::builder(
            self.orm.clone(),
            erp_security::jobs::SecurityJobPrincipalResolver,
        )
        .only_caller_kinds(&[
            "mass_mailing.send_campaign".into(),
            erp_addon_mail::outgoing::KIND.into(),
        ])
        .unwrap()
        .build()
        .unwrap()
    }

    /// Work through everything that is queued.
    async fn work(&self) {
        let runner = self.runner();
        loop {
            let jobs = runner.claim(32).await.unwrap();
            if jobs.is_empty() {
                break;
            }
            for job in jobs {
                runner.run_claimed(job).await.unwrap();
            }
        }
    }

    /// The first chunk of the sending job, as the queue runs it before a worker stops.
    async fn first_chunk(&self, user: i64, campaign: i64) {
        let mut tx = self.begin(user).await;
        self.chunk(&mut tx, campaign).await;
        tx.commit().await.unwrap();
    }

    async fn chunk(&self, tx: &mut Transaction, campaign: i64) {
        let args = StepArgs {
            payload: json!({"id": campaign}),
            progress: None,
            attempt: 1,
        };
        let done: StepOutcome = tx
            .env()
            .records("mailing.mailing")
            .unwrap()
            .call(tx, "_send_chunk", (args,))
            .await
            .unwrap();
        assert!(!done.finished);
    }

    /// Until another connection waits for a lock, at most ten seconds.
    async fn blocked(&self) {
        for _ in 0..200 {
            if self.count(WAITING, 0).await > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// Status, sending stopped and failed deliveries, as the operator reads them on the form.
    async fn shown(&self, campaign: i64) -> (String, bool, i64) {
        let mut tx = self.begin(self.colleague).await;
        let row = open(&tx, "mailing.mailing", campaign);
        let state = text(&mut tx, &row, "state").await;
        let stalled = row.cell(&mut tx, "stalled").await.unwrap() == Cell::Bool(true);
        let Cell::Int(failed) = row.cell(&mut tx, "failed_count").await.unwrap() else {
            panic!("failed_count is a number")
        };
        tx.rollback().await.unwrap();
        (state, stalled, i64::from(failed))
    }

    async fn count(&self, sql: &str, id: i64) -> i64 {
        let mut tx = self.begin(self.author).await;
        let found = number(&mut tx, sql, id).await;
        tx.rollback().await.unwrap();
        found
    }
}

const JOBS: &str = "SELECT count(*) FROM erp_job WHERE dedup_key='mailing:'||$1::bigint";
const WAITING: &str = "SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock'";
const TRACES: &str = "SELECT count(*) FROM mailing_trace WHERE mailing_id=$1::bigint";

/// `sql` uses its parameter or not; the condition keeps the statement's one parameter typed.
async fn number(tx: &mut Transaction, sql: &str, id: i64) -> i64 {
    let rows = if sql.contains("$1") {
        tx.query(sql, &[&id]).await
    } else {
        tx.query(sql, &[]).await
    };
    rows.unwrap()[0].get(0)
}

fn open(tx: &Transaction, model: &str, id: i64) -> Records {
    tx.env().records(model).unwrap().browse([id]).unwrap()
}

async fn text(tx: &mut Transaction, row: &Records, field: &str) -> String {
    match row.cell(tx, field).await.unwrap() {
        Cell::Str(value) => value.to_string(),
        Cell::Null => String::new(),
        other => panic!("{field}: {other:?}"),
    }
}

fn vals(fields: &[(&'static str, Cell)]) -> RawVals {
    fields.iter().fold(RawVals::new(), |row, (name, cell)| {
        row.set_cell(*name, cell.clone())
    })
}

async fn create(tx: &mut Transaction, model: &str, rows: Vec<RawVals>) -> Vec<i64> {
    tx.env()
        .records(model)
        .unwrap()
        .create(tx, rows)
        .await
        .unwrap()
        .ids()
}

#[track_caller]
fn refused(outcome: Result<()>, hint: &str) {
    let error = outcome.expect_err(hint);
    assert!(error.message().contains(hint), "{hint}: {error:?}");
}

fn run(body: impl Future<Output = ()> + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || tokio::runtime::Runtime::new().unwrap().block_on(body))
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn campaign_form_follows_the_active_company_and_honours_action_defaults() {
    run(async {
        let world = World::new().await;
        let mut tx = world.begin(world.author).await;
        let campaigns = tx.env().records("mailing.mailing").unwrap();
        assert_eq!(
            campaigns
                .default_get(&mut tx, &["company_id"])
                .await
                .unwrap()
                .get("company_id"),
            Some(&Value::Int(world.company))
        );
        assert!(
            !campaigns
                .default_get(&mut tx, &["name"])
                .await
                .unwrap()
                .contains_key("company_id")
        );
        tx.rollback().await.unwrap();
        drop(tx);
        let mut tx = world.office(&[world.second, world.company]).await;
        let campaigns = tx.env().records("mailing.mailing").unwrap();
        assert_eq!(
            campaigns
                .default_get(&mut tx, &["company_id"])
                .await
                .unwrap()
                .get("company_id"),
            Some(&Value::Int(world.second))
        );
        let explicit = campaigns
            .with_context([("default_company_id", Value::Int(world.company))])
            .default_get(&mut tx, &["company_id"])
            .await
            .unwrap();
        assert_eq!(explicit.get("company_id"), Some(&Value::Int(world.company)));
        tx.rollback().await.unwrap();
        drop(tx);
        world.db.cleanup().await.unwrap();
    });
}

#[test]
fn operators_check_cancel_resume_and_retry_a_campaign_themselves() {
    run(async {
        let world = World::new().await;
        let (author, colleague) = (world.author, world.colleague);
        let mut tx = world.begin(author).await;
        let list = create(
            &mut tx,
            "mailing.list",
            vec![vals(&[("name", Cell::Str("News".into()))])],
        )
        .await[0];
        // One name was pasted with a line break; the list needs two chunks of the sending job.
        let contacts = (0..45)
            .map(|n| {
                let name = if n == 3 { "Budi\nSantoso" } else { "Rina" };
                vals(&[
                    ("name", Cell::Str(name.into())),
                    ("email", Cell::Str(format!("reader{n}@example.test").into())),
                    ("list_id", Cell::Id(list)),
                    ("consent", Cell::Bool(true)),
                ])
            })
            .collect();
        create(&mut tx, "mailing.contact", contacts).await;
        let template = create(
            &mut tx,
            "mail.document.template",
            vec![vals(&[
                ("name", Cell::Str("News".into())),
                ("code", Cell::Str("mailing.news".into())),
                ("subject", Cell::Str("Halo {name}".into())),
                ("body", Cell::Str("See {link}. ({link})".into())),
            ])],
        )
        .await[0];
        let link = create(
            &mut tx,
            "link.tracker",
            vec![vals(&[
                ("name", Cell::Str("Offer".into())),
                (
                    "destination",
                    Cell::Str("https://shop.example.test/".into()),
                ),
                ("active", Cell::Bool(false)),
            ])],
        )
        .await[0];
        let tomorrow = tx
            .query(
                "SELECT (extract(epoch FROM now()+interval '1 day')*1000000)::bigint",
                &[],
            )
            .await
            .unwrap()[0]
            .get(0);
        let campaign = create(
            &mut tx,
            "mailing.mailing",
            vec![vals(&[
                ("name", Cell::Str("January".into())),
                ("list_id", Cell::Id(list)),
                ("template_id", Cell::Id(template)),
                (
                    "scheduled_at",
                    Cell::DateTime(DateTime::from_micros(tomorrow)),
                ),
            ])],
        )
        .await[0];
        tx.commit().await.unwrap();
        drop(tx);

        // Every problem that would only fail later in the queue is refused at the button.
        refused(
            world.press(author, campaign, "action_schedule").await,
            "cannot send email yet",
        );
        world.relay(Mode::Refuse);
        refused(
            world.press(author, campaign, "action_schedule").await,
            "active tracked link",
        );
        let mut tx = world.begin(author).await;
        open(&tx, "mailing.mailing", campaign)
            .write(&mut tx, vals(&[("tracked_link_id", Cell::Id(link))]))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        refused(
            world.press(author, campaign, "action_schedule").await,
            "active tracked link",
        );
        assert_eq!(world.shown(campaign).await, ("draft".into(), false, 0));
        assert_eq!(world.count(JOBS, campaign).await, 0);
        let mut tx = world.begin(author).await;
        open(&tx, "link.tracker", link)
            .write(&mut tx, vals(&[("active", Cell::Bool(true))]))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        // A second click changes nothing. A colleague stops the campaign and corrects it.
        for _ in 0..2 {
            world
                .press(author, campaign, "action_schedule")
                .await
                .unwrap();
        }
        assert_eq!(world.shown(campaign).await, ("scheduled".into(), false, 0));
        assert_eq!(world.count(JOBS, campaign).await, 1);
        world
            .press(colleague, campaign, "action_cancel")
            .await
            .unwrap();
        assert_eq!(world.shown(campaign).await, ("draft".into(), false, 0));
        assert_eq!(world.count(JOBS, campaign).await, 0);
        refused(
            world.press(author, campaign, "action_cancel").await,
            "Only a scheduled campaign",
        );
        let mut tx = world.begin(colleague).await;
        open(&tx, "mailing.mailing", campaign)
            .write(&mut tx, vals(&[("scheduled_at", Cell::Null)]))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        // The relay refuses every email: the operators see how many and why, and send them again.
        world
            .press(author, campaign, "action_schedule")
            .await
            .unwrap();
        world.work().await;
        assert_eq!(world.shown(campaign).await, ("queued".into(), false, 45));
        let mut tx = world.begin(colleague).await;
        let traces = open(&tx, "mailing.mailing", campaign)
            .related(&mut tx, "trace_ids")
            .await
            .unwrap();
        assert_eq!(traces.len(), 45);
        for trace in traces.iter() {
            assert_eq!(text(&mut tx, &trace, "delivery_state").await, "failed");
            assert_eq!(
                text(&mut tx, &trace, "delivery_error").await,
                "The relay refused the sender address."
            );
        }
        tx.rollback().await.unwrap();
        drop(tx);
        for button in ["action_schedule", "action_cancel"] {
            assert!(world.press(author, campaign, button).await.is_err());
        }
        world.relay(Mode::Accept);
        world
            .press(colleague, campaign, "action_retry_failed")
            .await
            .unwrap();
        world.work().await;
        assert_eq!(world.shown(campaign).await, ("queued".into(), false, 0));
        let mut sent = world.sent();
        assert_eq!(sent.len(), 45);
        sent.sort_by(|a, b| a.recipient.cmp(&b.recipient));
        sent.dedup_by(|a, b| a.recipient == b.recipient);
        assert_eq!(sent.len(), 45);
        // The full stop and the brackets of the template stay outside the links.
        for email in &sent {
            let url = email.body.split(['(', ')']).nth(1).unwrap();
            let link = format!("<a href=\"{url}\">{url}</a>");
            let html = email.html.as_deref().unwrap();
            assert!(html.contains(&format!(">See {link}. ({link})\n")), "{html}");
        }
        assert!(
            sent.iter()
                .any(|email| email.recipient == "reader3@example.test"
                    && email.subject == "Halo Budi Santoso")
        );
        assert!(sent.iter().all(|email| {
            email
                .body
                .contains("https://erp.example.test/erp/mailing/c/")
        }));
        // Mail programs offer the opt-out link that ends the recipient's own email.
        for email in &sent {
            let url = email.unsubscribe.as_deref().unwrap();
            assert!(url.starts_with("https://erp.example.test/erp/mailing/u/"));
            assert!(email.body.ends_with(&format!("Unsubscribe: {url}")));
        }
        refused(
            world.press(author, campaign, "action_retry_failed").await,
            "no failed deliveries",
        );
        world.work().await;
        assert!(
            world.sent().is_empty(),
            "nobody receives the campaign twice"
        );

        // Duplicate is the way to repeat a campaign, whatever its status.
        let mut tx = world.begin(author).await;
        let mut copies = Vec::new();
        for _ in 0..3 {
            let source = copies.last().copied().unwrap_or(campaign);
            let copy = open(&tx, "mailing.mailing", source)
                .copy(&mut tx, None)
                .await
                .unwrap();
            assert_eq!(text(&mut tx, &copy, "state").await, "draft");
            for (field, value) in [
                ("scheduled_at", Cell::Null),
                ("list_id", Cell::Id(list)),
                ("tracked_link_id", Cell::Id(link)),
            ] {
                assert_eq!(copy.cell(&mut tx, field).await.unwrap(), value, "{field}");
            }
            copies.push(copy.ids()[0]);
        }
        tx.commit().await.unwrap();
        drop(tx);
        let [stopped, resumed, corrected] = copies[..] else {
            panic!("three copies")
        };

        // Stopped while the job writes one chunk after the other: Cancel waits for the chunk at
        // work. The first one queued 40 recipients that the waiting call cannot see, so the call
        // repeats, as the call service does. It is final, and no waiting email leaves.
        world
            .press(author, stopped, "action_schedule")
            .await
            .unwrap();
        let runner = world.runner();
        let claimed = runner.claim(32).await.unwrap();
        assert_eq!(claimed.len(), 1);
        let mut presses = 0;
        let outcome = loop {
            presses += 1;
            let mut chunk = world.begin(author).await;
            chunk
                .execute(
                    "UPDATE erp_job SET items_done=items_done+1 WHERE dedup_key='mailing:'||$1::bigint",
                    &[&stopped],
                )
                .await
                .unwrap();
            world.chunk(&mut chunk, stopped).await;
            let (outcome, ()) =
                tokio::join!(world.press(colleague, stopped, "action_cancel"), async {
                    world.blocked().await;
                    chunk.commit().await.unwrap();
                });
            match outcome {
                Err(error) if error.retries_transaction() && presses < 2 => {}
                outcome => break outcome,
            }
        };
        outcome.unwrap();
        assert_eq!(presses, 2, "the first deliveries make the call repeat once");
        for job in claimed {
            runner.run_claimed(job).await.unwrap();
        }
        world.work().await;
        assert!(world.sent().is_empty());
        assert_eq!(world.count(JOBS, stopped).await, 0);
        assert_eq!(world.count(TRACES, stopped).await, 40);
        assert_eq!(world.shown(stopped).await, ("cancelled".into(), false, 40));
        for button in ["action_schedule", "action_cancel", "action_retry_failed"] {
            assert!(world.press(author, stopped, button).await.is_err());
        }

        // Stopped when a worker already has the job but nobody was queued: a draft again, and the
        // job ends by itself.
        world
            .press(author, corrected, "action_schedule")
            .await
            .unwrap();
        let claimed = runner.claim(32).await.unwrap();
        assert_eq!(claimed.len(), 1);
        world
            .press(colleague, corrected, "action_cancel")
            .await
            .unwrap();
        assert_eq!(world.shown(corrected).await, ("draft".into(), false, 0));
        refused(
            world.press(author, corrected, "action_schedule").await,
            "still stopping",
        );
        for job in claimed {
            runner.run_claimed(job).await.unwrap();
        }
        assert_eq!(world.count(JOBS, corrected).await, 0);
        assert_eq!(world.count(TRACES, corrected).await, 0);

        // A job that disappeared halfway: the campaign says so, and goes on where it stopped.
        world
            .press(author, resumed, "action_schedule")
            .await
            .unwrap();
        world.first_chunk(author, resumed).await;
        let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
            .await
            .unwrap();
        tx.execute(
            "DELETE FROM erp_job WHERE dedup_key='mailing:'||$1::bigint",
            &[&resumed],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(world.shown(resumed).await, ("scheduled".into(), true, 0));
        world
            .press(colleague, resumed, "action_schedule")
            .await
            .unwrap();
        assert_eq!(world.shown(resumed).await, ("scheduled".into(), false, 0));
        world.work().await;
        assert_eq!(world.shown(resumed).await, ("queued".into(), false, 0));
        let mut recipients: Vec<String> = world
            .sent()
            .into_iter()
            .map(|email| email.recipient)
            .collect();
        assert_eq!(recipients.len(), 45);
        recipients.sort();
        recipients.dedup();
        assert_eq!(recipients.len(), 45, "nobody receives the campaign twice");

        let mut tx = world.begin(author).await;
        for (model, expected) in [
            ("mailing.mailing", "action_retry_failed"),
            ("mailing.trace", "delivery_error"),
        ] {
            let views = erp_addon_web::metadata_test_support::test_get_views(
                &tx.env(),
                &mut tx,
                model,
                ["list", "form"]
                    .map(|kind| Value::list([Value::False, Value::str(kind)]))
                    .into(),
                32 * 1024 * 1024,
            )
            .await
            .unwrap();
            assert!(serde_json::to_string(&views).unwrap().contains(expected));
        }
        tx.rollback().await.unwrap();
        drop(tx);
        world.db.cleanup().await.unwrap();
    });
}

#[test]
fn consent_keeps_the_latest_decision_and_events_count_on_the_company_day() {
    run(async {
        let world = World::new().await;
        world.relay(Mode::Accept);
        let mut tx = world.begin(world.author).await;
        let list = create(
            &mut tx,
            "mailing.list",
            vec![vals(&[
                ("name", Cell::Str("News".into())),
                ("accept_subscriptions", Cell::Bool(true)),
            ])],
        )
        .await[0];
        let contact = |email: &str, consent: Option<bool>| {
            let row = vals(&[
                ("name", Cell::Str("Ani".into())),
                ("email", Cell::Str(email.into())),
                ("list_id", Cell::Id(list)),
            ]);
            match consent {
                Some(consent) => row.set_cell("consent", Cell::Bool(consent)),
                None => row,
            }
        };
        let contacts = create(
            &mut tx,
            "mailing.contact",
            vec![
                contact("asked@example.test", None),
                contact("declined@example.test", Some(false)),
                contact("reader@example.test", Some(true)),
            ],
        )
        .await;
        let [asked, declined, reader] = contacts[..] else {
            panic!("three contacts")
        };
        let template = create(
            &mut tx,
            "mail.document.template",
            vec![vals(&[
                ("name", Cell::Str("News".into())),
                ("code", Cell::Str("mailing.news".into())),
                ("subject", Cell::Str("News".into())),
                ("body", Cell::Str("Hello {name}".into())),
            ])],
        )
        .await[0];
        let campaign = create(
            &mut tx,
            "mailing.mailing",
            vec![vals(&[
                ("name", Cell::Str("January".into())),
                ("list_id", Cell::Id(list)),
                ("template_id", Cell::Id(template)),
            ])],
        )
        .await[0];
        tx.commit().await.unwrap();
        drop(tx);

        // The website form subscribes an address nobody asked before, never one that declined.
        let subscribe = async |email: &str| {
            let mut tx = world.begin(world.website).await;
            open(&tx, "mailing.list", list)
                .call::<_, ()>(
                    &mut tx,
                    "subscribe",
                    ("Ani".to_owned(), email.to_owned(), true),
                )
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        const SUBSCRIBED: &str = "SELECT count(*) FROM mailing_contact WHERE id=$1::bigint AND consent AND subscribed_at IS NOT NULL";
        subscribe("Asked@example.test").await;
        subscribe("declined@example.test").await;
        assert_eq!(world.count(SUBSCRIBED, asked).await, 1);
        assert_eq!(world.count(SUBSCRIBED, declined).await, 0);

        // Repeating a decision keeps its date, also for a selection of several contacts.
        const DATES: &str = "SELECT COALESCE(sum(extract(epoch FROM subscribed_at)*1000000),0)::bigint FROM mailing_contact WHERE id=$1::bigint";
        let consent = async |ids: &[i64], value: bool| {
            let mut tx = world.begin(world.colleague).await;
            tx.env()
                .records("mailing.contact")
                .unwrap()
                .browse(ids.iter().copied())
                .unwrap()
                .write(&mut tx, vals(&[("consent", Cell::Bool(value))]))
                .await
                .unwrap();
            tx.commit().await.unwrap();
        };
        let first = world.count(DATES, asked).await;
        consent(&[asked, declined], true).await;
        assert_eq!(world.count(DATES, asked).await, first);
        assert_eq!(world.count(SUBSCRIBED, declined).await, 1);
        consent(&[asked, declined], false).await;
        subscribe("asked@example.test").await;
        assert_eq!(world.count(SUBSCRIBED, asked).await, 0);

        // The opt-out link of an email also withdraws a consent that was renewed after it, as
        // often as it is renewed. The campaign counts the recipient once.
        let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
            .await
            .unwrap();
        // This company's calendar day differs from the UTC day at every hour of a test run.
        tx.execute(
            "UPDATE res_company SET tz=CASE WHEN extract(hour FROM now() AT TIME ZONE 'UTC')>=10
                THEN 'Pacific/Kiritimati' ELSE 'Pacific/Pago_Pago' END WHERE id=$1::bigint",
            &[&world.company],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        // Nobody would receive the campaign: the button says so, and it stays a draft. For a later
        // date contacts may still arrive.
        let change = async |model: &str, id: i64, fields: &[(&'static str, Cell)]| {
            let mut tx = world.begin(world.author).await;
            let row = open(&tx, model, id);
            row.write(&mut tx, vals(fields)).await.unwrap();
            tx.commit().await.unwrap();
        };
        let tag = |tag: &str| ("audience_tag", Cell::Str(tag.into()));
        for id in [asked, declined, reader] {
            change("mailing.contact", id, &[tag("VIP")]).await;
        }
        let day = 24 * 3600 * 1_000_000;
        let now = DateTime::now().micros();
        for (at, queued) in [
            (Cell::Null, false),
            (Cell::DateTime(DateTime::from_micros(now - day)), false),
            (Cell::DateTime(DateTime::from_micros(now + day)), true),
        ] {
            change(
                "mailing.mailing",
                campaign,
                &[tag("vip"), ("scheduled_at", at)],
            )
            .await;
            let pressed = world.press(world.author, campaign, "action_schedule").await;
            if queued {
                pressed.unwrap();
                assert_eq!(world.shown(campaign).await.0, "scheduled");
                world
                    .press(world.author, campaign, "action_cancel")
                    .await
                    .unwrap();
            } else {
                refused(pressed, "No subscribed contact matches this audience.");
            }
            assert_eq!(world.shown(campaign).await, ("draft".into(), false, 0));
            assert_eq!(world.count(JOBS, campaign).await, 0);
        }
        change(
            "mailing.mailing",
            campaign,
            &[tag("VIP"), ("scheduled_at", Cell::Null)],
        )
        .await;
        let mut tx = world.begin(world.author).await;
        let blocked = create(
            &mut tx,
            "mailing.blacklist",
            vec![vals(&[("email", Cell::Str("reader@example.test".into()))])],
        )
        .await[0];
        tx.commit().await.unwrap();
        drop(tx);
        refused(
            world.press(world.author, campaign, "action_schedule").await,
            "No subscribed contact matches this audience.",
        );
        let mut tx = world.begin(world.author).await;
        open(&tx, "mailing.blacklist", blocked)
            .unlink(&mut tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        world
            .press(world.author, campaign, "action_schedule")
            .await
            .unwrap();
        world.work().await;
        let sent = world.sent();
        assert_eq!(sent.len(), 1, "only the subscribed reader");
        assert_eq!(sent[0].recipient, "reader@example.test");
        let (_, token) = sent[0].body.rsplit_once("/erp/mailing/u/").unwrap();
        consent(&[reader], false).await;
        for _ in 0..2 {
            consent(&[reader], true).await;
            assert_eq!(world.count(SUBSCRIBED, reader).await, 1);
            let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
                .await
                .unwrap();
            for _ in 0..2 {
                erp_addon_mass_mailing::tracking::unsubscribe(&mut tx, token)
                    .await
                    .unwrap();
            }
            tx.commit().await.unwrap();
            drop(tx);
            assert_eq!(world.count(SUBSCRIBED, reader).await, 0);
        }
        assert_eq!(
            world
                .count(
                    "SELECT count(*) FROM mailing_performance p JOIN res_company c ON c.id=p.company_id
                      WHERE p.mailing_id=$1::bigint AND p.sent_count=1 AND p.unsubscribed_count=1
                        AND p.date=(now() AT TIME ZONE c.tz)::date",
                    campaign,
                )
                .await,
            1
        );
        world.db.cleanup().await.unwrap();
    });
}

#[test]
fn the_administrator_opens_the_document_and_the_job_of_an_outgoing_email() {
    run(async {
        let world = World::new().await;
        world.relay(Mode::Accept);
        let contact = world.customer(world.company).await;
        let email = world.email(contact, "Offer 7").await;
        // The job waits in the queue; once it has run, only its history is left.
        for job in ["ir.job", "ir.job.run"] {
            let mut tx = world.office(&[world.company]).await;
            let row = open(&tx, "mail.outgoing", email);
            for (button, name, model) in [
                ("action_open_document", "Source document", "res.partner"),
                ("action_open_job", "Job history", job),
            ] {
                let answer: Value = row.call(&mut tx, button, ()).await.unwrap();
                let shown: Value = row
                    .call(&mut tx, "erp_normalize_action_result", (1_u64, answer))
                    .await
                    .unwrap();
                let Value::Json(shown) = shown else {
                    panic!("a web action envelope")
                };
                let shown = &shown["result"];
                assert_eq!(shown["kind"], "current_window", "{shown}");
                assert_eq!(shown["name"], name);
                assert_eq!(shown["model"], model);
                assert_eq!(shown["views"][0]["type"], "form");
                if button == "action_open_document" {
                    assert_eq!(shown["res_id"], contact);
                }
            }
            tx.rollback().await.unwrap();
            drop(tx);
            world.work().await;
        }
    });
}

#[test]
fn the_sender_of_a_document_email_hears_that_it_did_not_arrive() {
    run(async {
        let world = World::new().await;
        let contact = world.customer(world.second).await;

        // Refused for good: one note for the sender, also after the same email failed again.
        world.relay(Mode::Refuse);
        let failed = "Email \"Offer 7\" to customer@example.test was not delivered";
        let mut last = 0;
        for _ in 0..2 {
            last = world.email(contact, "Offer 7").await;
            world.work().await;
            let (state, notes) = world.told(last, contact).await;
            assert_eq!(state, "failed");
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert_eq!((notes[0].0, notes[0].1.as_str()), (world.admin, failed));
            assert!(
                notes[0]
                    .2
                    .starts_with("The relay refused the sender address.\n"),
                "{notes:?}"
            );
            assert!(notes[0].2.contains("send the document again"), "{notes:?}");
        }

        // The administrator repairs the cause and sends it again with the first company current.
        world.relay(Mode::Accept);
        let mut tx = world.office(&[world.company, world.second]).await;
        open(&tx, "mail.outgoing", last)
            .call::<(), bool>(&mut tx, "action_retry", ())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        world.work().await;
        assert_eq!(
            world.told(last, contact).await,
            ("accepted".to_owned(), vec![])
        );
        assert_eq!(world.sent().len(), 1);

        // No answer after the content was sent: it may have arrived.
        world.relay(Mode::Silent);
        let silent = world.email(contact, "Offer 8").await;
        world.work().await;
        let (state, notes) = world.told(silent, contact).await;
        assert_eq!(state, "uncertain");
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].1,
            "Email \"Offer 8\" to customer@example.test may not have arrived"
        );

        // A busy relay is asked again for hours; only the last refusal is told.
        world.relay(Mode::Busy);
        let busy = world.email(contact, "Offer 9").await;
        for (made, wait) in [(0, 30), (1, 60), (7, 3600), (10, 3600), (11, 0)] {
            let mut tx = world.begin(world.author).await;
            tx.execute(
                "UPDATE mail_outgoing SET attempts=$2::integer WHERE id=$1::bigint",
                &[&busy, &made],
            )
            .await
            .unwrap();
            tx.execute(
                "UPDATE erp_job SET run_after=clock_timestamp() WHERE state='ready'",
                &[],
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            drop(tx);
            world.work().await;
            let (state, notes) = world.told(busy, contact).await;
            if wait == 0 {
                assert_eq!(state, "failed");
                assert_eq!(notes.len(), 2);
                assert!(notes[1].2.starts_with("The mailbox is busy."));
                continue;
            }
            assert_eq!((state.as_str(), notes.len()), ("pending", 1));
            let left = world
                .count(
                    "SELECT round(extract(epoch FROM j.run_after-clock_timestamp()))::bigint
                       FROM erp_job j JOIN mail_outgoing m ON m.job_uuid::uuid=j.job_uuid
                      WHERE m.id=$1::bigint",
                    busy,
                )
                .await;
            assert!((wait - 10..=wait).contains(&left), "{made}: {left}");
        }

        // A job that is gone is noticed by the server; it tells the sender once.
        world.relay(Mode::Accept);
        let lost = world.email(contact, "Offer 10").await;
        for _ in 0..2 {
            let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
                .await
                .unwrap();
            tx.execute(
                "DELETE FROM erp_job j USING mail_outgoing m
                  WHERE m.id=$1::bigint AND j.job_uuid=m.job_uuid::uuid",
                &[&lost],
            )
            .await
            .unwrap();
            erp_addon_mail::outgoing::recover_stopped(&mut tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            drop(tx);
            let (state, notes) = world.told(lost, contact).await;
            assert_eq!((state.as_str(), notes.len()), ("failed", 3));
            assert_eq!(notes[2].0, world.admin);
        }

        // The administrator sends a colleague's email again. The colleague is told of the document
        // in the own company, and never of one in a company that is closed to the colleague.
        world.relay(Mode::Refuse);
        for (company, told) in [(world.company, 1), (world.second, 0)] {
            let contact = world.customer(company).await;
            let email = world.email(contact, "Offer 11").await;
            let mut tx = world.begin(world.author).await;
            tx.execute(
                "UPDATE mail_message m SET create_uid=$2::bigint FROM mail_outgoing o
                  WHERE o.id=$1::bigint AND m.id=o.message_id",
                &[&email, &world.author],
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            drop(tx);
            world.work().await;
            let (state, notes) = world.told(email, contact).await;
            assert_eq!((state.as_str(), notes.len()), ("failed", told), "{notes:?}");
            assert!(notes.iter().all(|note| note.0 == world.author));
        }

        // The job stops for good when the sender lost the company of the document. The sender is
        // still an active user, but neither hears of the closed document nor follows it.
        world.relay(Mode::Accept);
        let closed = world.customer(world.second).await;
        let revoked = world.email(closed, "Offer 12").await;
        let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
            .await
            .unwrap();
        open(&tx, "res.users", world.admin)
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "company_ids",
                    [Command::unlink(RecId::from_real(world.second).unwrap())],
                ),
            )
            .await
            .unwrap();
        tx.execute(
            "DELETE FROM mail_followers WHERE res_model='res.partner' AND res_id=$1::bigint",
            &[&closed],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        world.work().await;
        let mut tx = erp_testkit::begin_audited_fixture(&world.orm, SUPERUSER_ID)
            .await
            .unwrap();
        erp_addon_mail::outgoing::recover_stopped(&mut tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(
            world.told(revoked, closed).await,
            ("failed".to_owned(), vec![])
        );
        const FOLLOWERS: &str = "SELECT count(*) FROM mail_followers WHERE res_model='res.partner' AND res_id=$1::bigint";
        assert_eq!(world.count(FOLLOWERS, closed).await, 0);
        assert!(world.sent().is_empty());
    });
}

#[test]
fn a_notification_is_written_with_the_rights_of_its_recipient_when_it_is_sent() {
    run(async {
        let world = World::new().await;
        world.relay(Mode::Accept);
        let contact = world.customer(world.company).await;
        let colleague = world
            .contact_of(world.colleague, "colleague@example.test")
            .await;
        let pending = ("pending".to_owned(), None, None);

        // Nothing changes without the option, and what waited is not sent once it is on.
        let (_, early) = world.post(contact, "Before the relay", &[colleague]).await;
        world
            .sql(&format!(
                "INSERT INTO mail_smtp_relay(name,company_id,profile,sender)
                 VALUES ('Office',{},'office','office@example.test')",
                world.company
            ))
            .await;
        let (_, off) = world.post(contact, "Before the option", &[colleague]).await;
        world
            .sql("UPDATE mail_smtp_relay SET send_notifications=true")
            .await;
        world.work().await;
        assert_eq!(world.receipt(early[0]).await, pending);
        assert_eq!(world.receipt(off[0]).await, pending);
        assert!(world.sent().is_empty());

        // A contact without a user is never sent the text of a message.
        let customer = world.customer(world.company).await;
        world
            .sql(&format!(
                "UPDATE res_partner SET email='customer@example.test' WHERE id={customer}"
            ))
            .await;
        let (message, receipts) = world
            .post(
                contact,
                "Price is <b>5</b> & more\nSecond line",
                &[colleague, customer],
            )
            .await;
        let kept = world
            .count(
                "SELECT count(*) FROM mail_outgoing WHERE message_id=$1::bigint
                    AND body IS NULL AND subject='Notification'",
                message,
            )
            .await;
        assert_eq!(kept, 1, "the queue holds no text");
        world.work().await;
        let sent = world.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].recipient, "colleague@example.test");
        assert_eq!(sent[0].subject, "author: Customer");
        let body = &sent[0].body;
        assert!(body.starts_with("author wrote on Customer:\n\n"), "{body}");
        assert!(
            body.contains("\n\nPrice is <b>5</b> & more\nSecond line\n\n"),
            "{body}"
        );
        assert!(body.contains("https://erp.example.test/erp"), "{body}");
        assert!(sent[0].html.is_none());
        let accepted = ("delivered".to_owned(), Some("accepted".to_owned()), None);
        assert_eq!(world.receipt(receipts[0]).await, accepted);
        assert_eq!(world.receipt(receipts[1]).await, pending);

        // The same receipts again are the same delivery.
        let mut tx = world.server().await;
        queue_notifications(&mut tx, &receipts).await.unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        world.work().await;
        assert!(world.sent().is_empty());

        // Two users of one mailbox get one email.
        let author = world
            .contact_of(world.author, "colleague@example.test")
            .await;
        let (_, shared) = world.post(contact, "Shared", &[colleague, author]).await;
        world.work().await;
        assert_eq!(world.sent().len(), 1);
        for receipt in shared {
            assert_eq!(world.receipt(receipt).await.0, "delivered");
        }

        // The recipient lost the record, the address or the option before the email left.
        for (change, undo) in [
            (
                format!(
                    "UPDATE res_partner SET company_id={} WHERE id={contact}",
                    world.second
                ),
                format!(
                    "UPDATE res_partner SET company_id={} WHERE id={contact}",
                    world.company
                ),
            ),
            (
                format!("UPDATE res_partner SET email='new@example.test' WHERE id={colleague}"),
                format!(
                    "UPDATE res_partner SET email='colleague@example.test' WHERE id={colleague}"
                ),
            ),
            (
                "UPDATE mail_smtp_relay SET send_notifications=false".to_owned(),
                "UPDATE mail_smtp_relay SET send_notifications=true".to_owned(),
            ),
        ] {
            let (_, receipts) = world.post(contact, "Secret price", &[colleague]).await;
            world.sql(&change).await;
            world.work().await;
            assert!(world.sent().is_empty(), "{change}");
            assert_eq!(
                world.receipt(receipts[0]).await,
                (
                    "revoked".to_owned(),
                    Some("failed".to_owned()),
                    Some("The recipient may not read this message by email any more.".to_owned())
                ),
                "{change}"
            );
            world.sql(&undo).await;
        }
        world.db.cleanup().await.unwrap();
    });
}

#[test]
fn a_notification_does_not_mix_with_the_email_of_its_document() {
    run(async {
        let world = World::new().await;
        world.relay(Mode::Accept);
        world
            .sql(&format!(
                "INSERT INTO mail_smtp_relay(name,company_id,profile,sender,send_notifications)
                 VALUES ('Office',{},'office','office@example.test',true)",
                world.company
            ))
            .await;
        let contact = world.customer(world.company).await;
        let colleague = world
            .contact_of(world.colleague, "colleague@example.test")
            .await;

        // A follower hears of the email to the customer without receiving its files.
        let offer = world.email(contact, "Offer 7").await;
        world
            .sql(&format!(
                "INSERT INTO mail_outgoing_attachment(outgoing_id,filename,mime_type,content)
                 VALUES ({offer},'Offer.pdf','application/pdf','%PDF'::bytea)"
            ))
            .await;
        let message = world
            .count(
                "SELECT message_id::bigint FROM mail_outgoing WHERE id=$1::bigint",
                offer,
            )
            .await;
        world.receipts(message, &[colleague]).await;
        world.work().await;
        let sent = world.sent();
        assert_eq!(sent.len(), 2);
        for email in &sent {
            let document = email.recipient == "customer@example.test";
            assert_eq!(email.attachments.len(), usize::from(document));
        }
        let mut tx = world.office(&[world.company]).await;
        let source = open(&tx, "res.partner", contact);
        let Value::Json(own) = own_delivery_status(&mut tx, &source).await.unwrap() else {
            panic!("a summary")
        };
        assert_eq!(*own, json!({"states":{"accepted":1}}));
        tx.rollback().await.unwrap();
        drop(tx);

        // The relay did not confirm: no second submission, and no activity for the author.
        world.relay(Mode::Silent);
        let (_, silent) = world.post(contact, "Silent", &[colleague]).await;
        world.work().await;
        world.relay(Mode::Accept);
        world.work().await;
        assert!(world.sent().is_empty());
        let (receipt, state, _) = world.receipt(silent[0]).await;
        assert_eq!(
            (receipt.as_str(), state.as_deref()),
            ("failed", Some("uncertain"))
        );
        let email = world
            .count(
                "SELECT id::bigint FROM mail_outgoing WHERE notification_id=$1::bigint",
                silent[0],
            )
            .await;
        let mut tx = world.office(&[world.company]).await;
        refused(
            open(&tx, "mail.outgoing", email)
                .call::<(), bool>(&mut tx, "action_retry", ())
                .await
                .map(drop),
            "A notification is not sent again.",
        );
        tx.rollback().await.unwrap();
        drop(tx);

        // A job that is gone settles the receipt.
        let (_, lost) = world.post(contact, "Lost", &[colleague]).await;
        world
            .sql(&format!(
                "DELETE FROM erp_job j USING mail_outgoing m
                  WHERE m.notification_id={} AND j.job_uuid=m.job_uuid::uuid",
                lost[0]
            ))
            .await;
        let mut tx = world.server().await;
        erp_addon_mail::outgoing::recover_stopped(&mut tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(world.receipt(lost[0]).await.0, "failed");
        assert_eq!(world.told(email, contact).await.1, vec![]);
        world.db.cleanup().await.unwrap();
    });
}

#[test]
fn the_html_of_a_document_email_says_what_its_approved_text_says() {
    run(async {
        let world = World::new().await;
        world.relay(Mode::Accept);
        let contact = world.customer(world.company).await;
        let own = "https://erp.example.test/erp/action-1?cids=1&active_id=2";
        let body = format!(
            "Hi <b>Rina</b>,\nsee {own}.\nNot https://erp.example.test.other.test/x or https://other.test/"
        );
        world.email_text(contact, "Offer 7", &body).await;
        world.work().await;
        let sent = world.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].body, body);
        let own = own.replace('&', "&amp;");
        assert_eq!(
            sent[0].html.as_deref(),
            Some(
                format!(
                    "<div>Hi &lt;b&gt;Rina&lt;/b&gt;,<br>see <a href=\"{own}\">{own}</a>.<br>\
                     Not https://erp.example.test.other.test/x or https://other.test/</div>"
                )
                .as_str()
            )
        );
        world.db.cleanup().await.unwrap();
    });
}
