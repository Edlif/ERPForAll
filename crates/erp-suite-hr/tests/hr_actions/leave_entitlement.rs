// SPDX-License-Identifier: MIT OR Apache-2.0
//! The balance that a draft shows, and balances that company closures, corrections and
//! cancellations change after the fact.
use super::*;
use erp_sdk::{UserId, ValueMap};

struct Leave {
    db: TestDb,
    orm: Orm,
    company: i64,
    admin: i64,
    worker: i64,
    officer: i64,
    person: i64,
    annual: i64,
}

impl Leave {
    /// The worker follows the office schedule of eight hours from Monday to Friday.
    async fn new() -> Self {
        let (db, orm) = installed("erp-suite-hr:hr_leave:v1", "hr_leave").await;
        let (company, worker, officer, _, person) = attendance::people(&db, &orm).await;
        let admin = db
            .client()
            .await
            .unwrap()
            .query_one(
                "SELECT id::bigint FROM res_users WHERE login='att-admin'",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        let annual = xid(&db, "hr_leave", "type_annual").await;
        let office = xid(&db, "hr_leave", "office_schedule").await;
        let leave = Self {
            db,
            orm,
            company,
            admin,
            worker,
            officer,
            person,
            annual,
        };
        let mut tx = leave.begin(admin).await;
        schedule(&mut tx, person, office).await;
        tx.commit().await.unwrap();
        leave
    }
    async fn begin(&self, user: i64) -> Transaction {
        self.orm.begin(UserId::new(user).unwrap()).await.unwrap()
    }
    async fn kind(&self, tx: &mut Transaction, name: &str) -> i64 {
        let vals = named(name).set_cell("company_id", Cell::Id(self.company));
        create(tx, "hr.leave.type", vals).await
    }
    async fn grant(&self, tx: &mut Transaction, kind: i64, vals: RawVals) -> i64 {
        let vals = vals
            .set_cell("name", Cell::Str("Grant".into()))
            .set_cell("employee_id", Cell::Id(self.person))
            .set_cell("company_id", Cell::Id(self.company))
            .set_cell("type_id", Cell::Id(kind));
        create(tx, "hr.leave.allocation", vals).await
    }
    async fn import(&self, tx: &mut Transaction, source: &str, kind: i64) {
        let vals = named("Calendar")
            .set_cell("company_id", Cell::Id(self.company))
            .set_cell("source", Cell::Str(source.into()))
            .set_cell("policy", Cell::Str("deduct".into()))
            .set_cell("type_id", Cell::Id(kind));
        let wizard = create(tx, "hr.leave.import", vals).await;
        for step in ["action_preview", "action_import"] {
            call(tx, "hr.leave.import", wizard, step).await.unwrap();
        }
    }
    async fn balance_at(&self, tx: &mut Transaction, day: &str) -> i64 {
        let args = (self.company, self.person, self.annual, day.to_owned());
        let model = tx.env().records("hr.leave.history.activation").unwrap();
        model.call(tx, "balance_at", args).await.unwrap()
    }
    /// The minutes that My leave shows to the worker today.
    async fn my_balance(&self, kind: i64) -> i64 {
        let mut tx = self.begin(self.worker).await;
        let model = tx.env().records("hr.leave.request").unwrap();
        let Value::Json(shown) = model
            .call::<_, Value>(&mut tx, "my_balances", ())
            .await
            .unwrap()
        else {
            panic!("expected balances")
        };
        tx.rollback().await.unwrap();
        let row = shown["balances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == kind)
            .unwrap();
        assert!(row.get("issue").is_none(), "{row}");
        row["minutes"].as_i64().unwrap()
    }
}

fn once(first: Date, minutes: i32) -> RawVals {
    RawVals::new()
        .set_cell("start_on", Cell::Date(first))
        .set_cell("minutes", Cell::Int(minutes))
}
fn monthly(first: Date, minutes: i32) -> RawVals {
    once(first, minutes).set_cell("frequency", Cell::Str("monthly".into()))
}
async fn schedule(tx: &mut Transaction, person: i64, schedule: i64) {
    let vals = RawVals::new().set_cell("work_schedule_id", Cell::Id(schedule));
    records(tx, "hr.employee", person)
        .write(tx, vals)
        .await
        .unwrap();
}
async fn request(tx: &mut Transaction, person: i64, kind: i64, first: Date, last: Date) -> i64 {
    let vals = named("Leave")
        .set_cell("employee_id", Cell::Id(person))
        .set_cell("type_id", Cell::Id(kind))
        .set_cell("start_on", Cell::Date(first))
        .set_cell("end_on", Cell::Date(last));
    create(tx, "hr.leave.request", vals).await
}

#[test]
fn collective_leave_may_run_ahead_of_the_accrual_without_blocking_the_leave_type() {
    run(|| async {
        let leave = Leave::new().await;
        let mut tx = leave.begin(leave.admin).await;
        let accrual = monthly(date(2027, 1, 1), 480);
        leave.grant(&mut tx, leave.annual, accrual).await;
        leave.import(&mut tx, "id27", leave.annual).await;
        for (day, minutes) in [
            ("2027-03-12", 0),
            ("2027-03-15", -480),
            ("2027-03-25", -960),
            ("2027-04-01", -480),
            ("2027-05-01", 0),
            ("2027-12-31", 1920),
        ] {
            assert_eq!(leave.balance_at(&mut tx, day).await, minutes, "{day}");
        }
        // The 2026 calendar closes eight working days that one granted day does not cover.
        let short = leave.kind(&mut tx, "Short allocation").await;
        leave
            .grant(&mut tx, short, once(date(2026, 1, 1), 480))
            .await;
        leave.import(&mut tx, "id26", short).await;
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(short).await, 480 - 8 * 480);

        let mut tx = leave.begin(leave.worker).await;
        let day = date(2027, 3, 16);
        let early = request(&mut tx, leave.person, leave.annual, day, day).await;
        let refused = call(&mut tx, "hr.leave.request", early, "action_submit")
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Validation);
        assert!(
            refused
                .message()
                .contains("short by 960 minutes on 2027-03-16"),
            "{refused}"
        );
        let day = date(2027, 8, 2);
        let covered = request(&mut tx, leave.person, leave.annual, day, day).await;
        call(&mut tx, "hr.leave.request", covered, "action_submit")
            .await
            .unwrap();
        tx.rollback().await.unwrap();
    });
}

/// A recent working day that every time zone has left behind.
fn past_workday() -> Date {
    let mut day = erp_sdk::DateTime::now().date();
    let mut back = 2;
    while back > 0 || !workday(day) {
        day = Date::from_days(day.days() - 1);
        back -= 1;
    }
    day
}
fn workday(day: Date) -> bool {
    // 1970-01-01 was a Thursday.
    (day.days() + 3).rem_euclid(7) < 5
}

#[test]
fn leave_that_has_started_is_given_back_by_hr_only() {
    run(|| async {
        let leave = Leave::new().await;
        let day = past_workday();
        let office = xid(&leave.db, "hr_leave", "office_schedule").await;
        let mut tx = leave.begin(leave.admin).await;
        leave
            .grant(&mut tx, leave.annual, once(date(2026, 1, 1), 5760))
            .await;
        let colleague = create(
            &mut tx,
            "hr.employee",
            employee("Officer", leave.company, None).set_cell("user_id", Cell::Id(leave.officer)),
        )
        .await;
        schedule(&mut tx, colleague, office).await;
        let vals = named("Family leave")
            .set_cell("company_id", Cell::Id(leave.company))
            .set_cell("needs_balance", Cell::Bool(false));
        let family = create(&mut tx, "hr.leave.type", vals).await;
        tx.commit().await.unwrap();
        drop(tx);

        // The officer reviews the worker, and the administrator reviews the officer.
        let mut taken = Vec::new();
        for (user, person, kind, reviewer) in [
            (leave.worker, leave.person, leave.annual, leave.officer),
            (leave.officer, colleague, family, leave.admin),
        ] {
            let mut tx = leave.begin(user).await;
            let id = request(&mut tx, person, kind, day, day).await;
            call(&mut tx, "hr.leave.request", id, "action_submit")
                .await
                .unwrap();
            tx.commit().await.unwrap();
            drop(tx);
            let mut tx = leave.begin(reviewer).await;
            call(&mut tx, "hr.leave.request", id, "action_approve")
                .await
                .unwrap();
            tx.commit().await.unwrap();
            drop(tx);
            let mut tx = leave.begin(user).await;
            assert_eq!(
                cell(&mut tx, "hr.leave.request", id, "may_cancel").await,
                Cell::Bool(false)
            );
            let refused = call(&mut tx, "hr.leave.request", id, "action_cancel")
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Access);
            assert_eq!(
                refused.message(),
                "This leave has started. Ask HR to cancel it."
            );
            assert_eq!(
                cell(&mut tx, "hr.leave.request", id, "state").await,
                Cell::Str("approved".into())
            );
            tx.rollback().await.unwrap();
            taken.push(id);
        }
        assert_eq!(leave.my_balance(leave.annual).await, 5280);

        let mut tx = leave.begin(leave.officer).await;
        assert_eq!(
            cell(&mut tx, "hr.leave.request", taken[0], "may_cancel").await,
            Cell::Bool(true)
        );
        call(&mut tx, "hr.leave.request", taken[0], "action_cancel")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(leave.annual).await, 5760);
        let mut tx = leave.begin(leave.admin).await;
        call(&mut tx, "hr.leave.request", taken[1], "action_cancel")
            .await
            .unwrap();
        tx.rollback().await.unwrap();
    });
}

#[test]
fn hr_managers_correct_an_allocation_while_approved_leave_stays_covered() {
    run(|| async {
        let leave = Leave::new().await;
        let minutes = |n: i32| RawVals::new().set_cell("minutes", Cell::Int(n));
        let mut tx = leave.begin(leave.admin).await;
        let bonus = leave.kind(&mut tx, "Bonus leave").await;
        let typed_wrong = leave
            .grant(&mut tx, bonus, once(date(2026, 1, 1), 57600))
            .await;
        let accrual = leave
            .grant(&mut tx, leave.annual, monthly(date(2027, 1, 1), 480))
            .await;
        tx.commit().await.unwrap();
        drop(tx);
        for user in [leave.officer, leave.worker] {
            let mut tx = leave.begin(user).await;
            let grant = records(&tx, "hr.leave.allocation", typed_wrong);
            let refused = tx
                .savepoint(async |tx| grant.write(tx, minutes(5760)).await)
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Access);
            let refused = tx
                .savepoint(async |tx| grant.unlink(tx).await)
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Access);
            tx.rollback().await.unwrap();
        }

        let mut tx = leave.begin(leave.admin).await;
        records(&tx, "hr.leave.allocation", typed_wrong)
            .write(&mut tx, minutes(5760))
            .await
            .unwrap();
        assert_eq!(leave.balance_at(&mut tx, "2027-12-31").await, 5760);
        let end = RawVals::new().set_cell("end_on", Cell::Date(date(2027, 3, 31)));
        records(&tx, "hr.leave.allocation", accrual)
            .write(&mut tx, end)
            .await
            .unwrap();
        assert_eq!(leave.balance_at(&mut tx, "2027-03-31").await, 1440);
        assert_eq!(leave.balance_at(&mut tx, "2027-12-31").await, 0);
        let moved = RawVals::new().set_cell("type_id", Cell::Id(bonus));
        // A refused ORM write aborts its transaction. Keep the successful edits for
        // the manager's next action, as separate requests would.
        let refused = tx
            .savepoint(async |tx| {
                records(tx, "hr.leave.allocation", accrual)
                    .write(tx, moved)
                    .await
            })
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Validation);
        records(&tx, "hr.leave.allocation", accrual)
            .unlink(&mut tx)
            .await
            .unwrap();
        assert_eq!(leave.balance_at(&mut tx, "2027-03-31").await, 0);
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(bonus).await, 5760);

        let day = past_workday();
        let mut tx = leave.begin(leave.worker).await;
        let taken = request(&mut tx, leave.person, bonus, day, day).await;
        call(&mut tx, "hr.leave.request", taken, "action_submit")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = leave.begin(leave.officer).await;
        call(&mut tx, "hr.leave.request", taken, "action_approve")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = leave.begin(leave.admin).await;
        let grant = records(&tx, "hr.leave.allocation", typed_wrong);
        let refused = tx
            .savepoint(async |tx| grant.write(tx, minutes(240)).await)
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Validation);
        assert!(refused.message().contains("short by 240"), "{refused}");
        let refused = tx
            .savepoint(async |tx| grant.unlink(tx).await)
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Validation);
        assert_eq!(
            cell(&mut tx, "hr.leave.allocation", typed_wrong, "minutes").await,
            Cell::Int(5760)
        );
        grant.write(&mut tx, minutes(480)).await.unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(bonus).await, 0);
    });
}

#[test]
fn collective_leave_taken_keeps_the_schedule_and_location_of_its_day() {
    run(|| async {
        let leave = Leave::new().await;
        let day = past_workday();
        let earlier = Date::from_days(day.days() - 7);
        let mut tx = leave.begin(leave.admin).await;
        let first = Date::from_days(day.days() - 60);
        leave.grant(&mut tx, leave.annual, once(first, 5760)).await;
        let part_time = create(&mut tx, "hr.work.schedule", named("Mornings")).await;
        for weekday in 1..=5 {
            let vals = RawVals::new()
                .set_cell("schedule_id", Cell::Id(part_time))
                .set_cell("weekday", Cell::Int(weekday))
                .set_cell("start_minute", Cell::Int(480))
                .set_cell("end_minute", Cell::Int(720));
            create(&mut tx, "hr.leave.interval", vals).await;
        }
        let branch = create(
            &mut tx,
            "hr.work.location",
            named("Branch").set_cell("company_id", Cell::Id(leave.company)),
        )
        .await;
        let closure = |day: Date, place: Option<i64>| {
            named("Bridge day")
                .set_cell("company_id", Cell::Id(leave.company))
                .set_cell("location_id", place.map_or(Cell::Null, Cell::Id))
                .set_cell("day", Cell::Date(day))
                .set_cell("kind", Cell::Str("collective".into()))
                .set_cell("type_id", Cell::Id(leave.annual))
        };
        create(&mut tx, "hr.leave.holiday", closure(earlier, None)).await;
        let elsewhere = Date::from_days(earlier.days() - 7);
        create(
            &mut tx,
            "hr.leave.holiday",
            closure(elsewhere, Some(branch)),
        )
        .await;
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(leave.annual).await, 5280);

        let mut tx = leave.begin(leave.admin).await;
        schedule(&mut tx, leave.person, part_time).await;
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(leave.annual).await, 5280);

        // The closure of the branch passed while the employee worked somewhere else.
        let mut tx = leave.begin(leave.admin).await;
        let place = RawVals::new().set_cell("work_location_id", Cell::Id(branch));
        records(&tx, "hr.employee", leave.person)
            .write(&mut tx, place)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(leave.annual).await, 5280);

        let mut tx = leave.begin(leave.admin).await;
        create(&mut tx, "hr.leave.holiday", closure(day, None)).await;
        tx.commit().await.unwrap();
        drop(tx);
        assert_eq!(leave.my_balance(leave.annual).await, 5040);
    });
}

/// The answer to an edit of the form of a draft, saved (`id`) or not.
async fn edit(tx: &mut Transaction, id: Option<i64>, values: ValueMap, changed: &[&str]) -> Value {
    let mut spec = erp_orm::Spec::new();
    for field in FORM {
        spec = spec.field(*field);
    }
    let model = tx.env().records("hr.leave.request").unwrap();
    model
        .browse(id)
        .unwrap()
        .onchange(
            tx,
            values,
            changed.iter().map(|f| (*f).to_owned()).collect(),
            spec,
        )
        .await
        .unwrap()
}
const FORM: &[&str] = &[
    "company_id",
    "employee_id",
    "type_id",
    "start_on",
    "end_on",
    "unit",
    "start_minute",
    "end_minute",
    "state",
    "minutes",
    "summary",
];
/// The text that the form shows after the edit, empty when it shows none.
fn shown(answer: &Value) -> String {
    let Value::Map(value) = key(answer, "value") else {
        panic!("expected form values: {answer:?}")
    };
    match value.get("summary") {
        Some(Value::Str(text)) => text.to_string(),
        None | Some(Value::False) => String::new(),
        other => panic!("not a summary: {other:?}"),
    }
}
async fn stored_requests(tx: &mut Transaction) -> i64 {
    tx.query("SELECT count(*) FROM hr_leave_request", &[])
        .await
        .unwrap()[0]
        .get(0)
}

#[test]
fn a_new_request_shows_its_duration_and_balance_without_being_saved() {
    run(|| async {
        let leave = Leave::new().await;
        let mut tx = leave.begin(leave.admin).await;
        let grant = once(date(2027, 1, 1), 1440);
        leave.grant(&mut tx, leave.annual, grant).await;
        let holiday = named("Office closure")
            .set_cell("company_id", Cell::Id(leave.company))
            .set_cell("day", Cell::Date(date(2027, 8, 4)));
        create(&mut tx, "hr.leave.holiday", holiday).await;
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = leave.begin(leave.worker).await;
        // A form that was just opened knows the employee and has nothing to say yet.
        let opened = edit(&mut tx, None, ValueMap::new(), &[]).await;
        assert_eq!(shown(&opened), "");
        let Value::Map(mut form) = key(&opened, "value").clone() else {
            panic!("expected defaults")
        };
        let form = Arc::make_mut(&mut form);
        assert_eq!(form.get("employee_id"), Some(&Value::Int(leave.person)));
        form.insert("type_id".into(), Value::Int(leave.annual));
        form.insert("start_on".into(), Value::str("2027-08-02"));
        assert_eq!(
            shown(&edit(&mut tx, None, form.clone(), &["type_id", "start_on"]).await),
            ""
        );
        // The same edit again shows the same text and leaves nothing behind either.
        for (last, text) in [
            (
                "2027-08-03",
                "Requested: 16 h 00 min. Balance after request on 2027-08-03: 8 h 00 min.",
            ),
            (
                "2027-08-03",
                "Requested: 16 h 00 min. Balance after request on 2027-08-03: 8 h 00 min.",
            ),
            (
                "2027-08-05",
                "Requested: 24 h 00 min. Balance after request on 2027-08-05: 0 h 00 min.\n\
                 Excluded days:\n2027-08-04 · Office closure",
            ),
            (
                "2027-08-06",
                "Requested: 32 h 00 min. The leave balance is short by 480 minutes on 2027-08-06. \
                 Ask HR to check the allocation.\nExcluded days:\n2027-08-04 · Office closure",
            ),
            (
                "2027-08-01",
                "Use one date for partial or hourly leave, or up to 366 days for full-day leave.",
            ),
        ] {
            form.insert("end_on".into(), Value::str(last));
            let answer = edit(&mut tx, None, form.clone(), &["end_on"]).await;
            assert_eq!(shown(&answer), text, "{last}");
        }
        form.insert("start_on".into(), Value::str("2027-08-07"));
        form.insert("end_on".into(), Value::str("2027-08-08"));
        assert_eq!(
            shown(&edit(&mut tx, None, form.clone(), &["start_on", "end_on"]).await),
            "This request contains no working minutes. Check the schedule and holidays."
        );
        assert_eq!(stored_requests(&mut tx).await, 0);

        // A saved draft follows the dates that were changed last, and submission keeps the text.
        let first = date(2027, 8, 2);
        let long = date(2027, 8, 6);
        let id = request(&mut tx, leave.person, leave.annual, first, long).await;
        let text = cell(&mut tx, "hr.leave.request", id, "summary").await;
        assert!(
            matches!(&text, Cell::Str(text) if text.contains("short by 480 minutes")),
            "{text:?}"
        );
        for _ in 0..2 {
            let refused = call(&mut tx, "hr.leave.request", id, "action_submit")
                .await
                .unwrap_err();
            assert_eq!(refused.kind(), ErrorKind::Validation);
            assert_eq!(
                cell(&mut tx, "hr.leave.request", id, "state").await,
                Cell::Str("draft".into())
            );
        }
        let covered = "Requested: 16 h 00 min. Balance after request on 2027-08-03: 8 h 00 min.";
        form.insert("start_on".into(), Value::str("2027-08-02"));
        form.insert("end_on".into(), Value::str("2027-08-03"));
        let answer = edit(&mut tx, Some(id), form.clone(), &["end_on"]).await;
        assert_eq!(shown(&answer), covered);
        assert_eq!(
            cell(&mut tx, "hr.leave.request", id, "end_on").await,
            Cell::Date(long)
        );
        records(&tx, "hr.leave.request", id)
            .write(
                &mut tx,
                RawVals::new().set_cell("end_on", Cell::Date(date(2027, 8, 3))),
            )
            .await
            .unwrap();
        let text = cell(&mut tx, "hr.leave.request", id, "summary").await;
        assert_eq!(text, Cell::Str(covered.into()));
        call(&mut tx, "hr.leave.request", id, "action_submit")
            .await
            .unwrap();
        let repeated = call(&mut tx, "hr.leave.request", id, "action_submit")
            .await
            .unwrap_err();
        assert_eq!(repeated.kind(), ErrorKind::Access);
        assert_eq!(cell(&mut tx, "hr.leave.request", id, "summary").await, text);
        assert_eq!(
            cell(&mut tx, "hr.leave.request", id, "minutes").await,
            Cell::Int(960)
        );
        assert_eq!(stored_requests(&mut tx).await, 1);
        tx.rollback().await.unwrap();
    });
}

/// Everybody can choose a colleague in the form, because the directory of employees is open.
#[test]
fn the_form_of_a_request_does_not_show_the_balance_of_a_colleague() {
    run(|| async {
        let leave = Leave::new().await;
        let mut tx = leave.begin(leave.admin).await;
        let office = xid(&leave.db, "hr_leave", "office_schedule").await;
        let colleague: i64 = tx
            .query(
                "SELECT e.id::bigint FROM hr_employee e JOIN res_users u ON u.id=e.user_id
                  WHERE u.login='att-other'",
                &[],
            )
            .await
            .unwrap()[0]
            .get(0);
        schedule(&mut tx, colleague, office).await;
        let grant = once(date(2027, 1, 1), 1440)
            .set_cell("name", Cell::Str("Grant".into()))
            .set_cell("employee_id", Cell::Id(colleague))
            .set_cell("company_id", Cell::Id(leave.company))
            .set_cell("type_id", Cell::Id(leave.annual));
        create(&mut tx, "hr.leave.allocation", grant).await;
        let day = date(2027, 8, 2);
        let theirs = request(&mut tx, colleague, leave.annual, day, day).await;
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = leave.begin(leave.worker).await;
        let own = request(&mut tx, leave.person, leave.annual, day, day).await;
        tx.commit().await.unwrap();
        drop(tx);
        let form = ValueMap::from([
            ("company_id".into(), Value::Int(leave.company)),
            ("employee_id".into(), Value::Int(colleague)),
            ("type_id".into(), Value::Int(leave.annual)),
            ("start_on".into(), Value::str("2027-08-02")),
            ("end_on".into(), Value::str("2027-08-02")),
            ("unit".into(), Value::str("day")),
            ("state".into(), Value::str("draft")),
        ]);
        let balance = "Balance after request on 2027-08-02: 16 h 00 min.";
        let mut tx = leave.begin(leave.worker).await;
        for id in [None, Some(own)] {
            let answer = edit(&mut tx, id, form.clone(), &["employee_id"]).await;
            assert_eq!(shown(&answer), "", "{id:?}");
        }
        // Code that reads the draft with system rights gets the text, as it does after submission.
        let draft = records(&tx, "hr.leave.request", theirs).sudo(true);
        let text = draft.cell(&mut tx, "summary").await.unwrap();
        assert!(
            matches!(&text, Cell::Str(text) if text.contains(balance)),
            "{text:?}"
        );
        tx.rollback().await.unwrap();
        drop(tx);
        // HR and the line manager may read the allocation, so the form tells them.
        let mut tx = leave.begin(leave.officer).await;
        let answer = edit(&mut tx, None, form.clone(), &["employee_id"]).await;
        assert!(shown(&answer).contains(balance), "{answer:?}");
        tx.rollback().await.unwrap();
        drop(tx);
        let mut tx = leave.begin(leave.admin).await;
        records(&tx, "hr.employee", colleague)
            .write(
                &mut tx,
                RawVals::new().set_cell("parent_id", Cell::Id(leave.person)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut tx = leave.begin(leave.worker).await;
        let answer = edit(&mut tx, None, form, &["employee_id"]).await;
        assert!(shown(&answer).contains(balance), "{answer:?}");
        tx.rollback().await.unwrap();
    });
}
