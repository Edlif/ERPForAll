// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn open_cards_and_drills_follow_remaining_installments() {
    big_stack(run);
}

async fn run() {
    let (db, orm) = install().await;
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let company = xml_id(&mut tx, "base", "main_company").await;
    let b = books(&mut tx, company).await;
    let domestic = id_of(
        &mut tx,
        &format!("SELECT currency_id FROM res_company WHERE id={company}"),
    )
    .await;
    let foreign = id_of(
        &mut tx,
        &format!("SELECT id FROM res_currency WHERE id<>{domestic} ORDER BY id LIMIT 1"),
    )
    .await;
    let today = tx.env().context_today().unwrap();
    let past = Date::from_days(today.days() - 5);
    let future = Date::from_days(today.days() + 5);
    // Use ledger snapshots so both forms of an open item are represented: unmatched rows
    // have no projection, and fully exhausted installments can still lack a full group.
    let mut docs = Vec::new();
    for (journal, kind, state, currency, amount) in [
        (b.sale, "out_invoice", "partial", foreign, 100i64),
        (b.sale, "out_refund", "not_paid", domestic, -7),
        (b.sale, "out_invoice", "paid", domestic, 30),
        (b.sale, "entry", "not_paid", domestic, 500),
        (b.purchase, "in_invoice", "partial", foreign, -170),
        (b.purchase, "in_refund", "not_paid", domestic, 10),
    ] {
        let id:i64=tx.query("INSERT INTO account_move(company_id,journal_id,move_type,state,payment_state,currency_id,date,invoice_date_due) VALUES ($1,$2,$3,'posted',$4,$5,$6,$7) RETURNING id",
            &[&company,&journal,&kind,&state,&currency,&past,&future]).await.unwrap()[0].get(0);
        docs.push(id);
        let account = if journal == b.sale {
            b.receivable
        } else {
            b.payable
        };
        let mut terms = vec![(amount, past, None)];
        if kind == "out_invoice" && state == "partial" {
            terms = vec![(60, past, Some(0)), (40, future, Some(10))];
        } else if kind == "in_invoice" {
            terms = vec![(-90, past, Some(-20)), (-80, future, None)];
        } else if kind == "out_refund" {
            terms = vec![(amount, future, None)];
        }
        for (booked, maturity, remaining) in terms {
            let native = num(booked);
            let factor = if currency == foreign { 2 } else { 1 };
            let fx = num(booked * factor);
            let id:i64=tx.query("INSERT INTO account_move_line(move_id,journal_id,company_id,account_id,currency_id,parent_state,display_type,date,date_maturity,balance,amount_currency) VALUES ($1,$2,$3,$4,$5,'posted','payment_term',$6,$7,$8,$9) RETURNING id",
              &[&id,&journal,&company,&account,&currency,&past,&maturity,&native,&fx]).await.unwrap()[0].get(0);
            if let Some(remaining) = remaining {
                tx.execute("INSERT INTO account_open_item(line_id,company_id,account_id,currency_id,balance,amount_currency,amount_residual,amount_residual_currency,component_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$1::int8::int4)",
                  &[&id,&company,&account,&currency,&native,&fx,&num(remaining),&num(remaining*factor)]).await.unwrap();
            }
        }
    }
    for (journal, label, expected, doc_ids) in [
        (b.sale, "Unpaid", 3, vec![docs[0], docs[1]]),
        (b.sale, "Late", 0, vec![]),
        (b.purchase, "To pay", 90, vec![docs[4], docs[5]]),
        (b.purchase, "Late", 10, vec![docs[4], docs[5]]),
    ] {
        let card = card(&mut tx, company, journal).await.unwrap();
        let figure = stat(&card, label);
        assert_eq!(amount(&figure["amount"]), num(expected), "{label}");
        assert_eq!(figure["currency_id"], domestic, "{label}");
        assert_eq!(figure["count"], doc_ids.len(), "{label}");
        let mut found = records(&tx, company, "account.move")
            .search(&mut tx, &Domain::from_json(&figure["domain"]).unwrap())
            .await
            .unwrap()
            .ids();
        found.sort_unstable();
        assert_eq!(found, doc_ids, "{label}");
    }
    tx.rollback().await.unwrap();
    drop(tx);
    drop(orm);
    db.cleanup().await.unwrap();
}

fn num(value: i64) -> Decimal {
    Decimal::from(value)
}
