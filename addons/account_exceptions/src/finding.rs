// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the check finds (`account.exception`), its history, and the verified bank accounts that a
//! changed one is compared with. People only read these rows: the check and the review write them
//! by SQL.

use erp_sdk::prelude::*;

/// One finding on a posted entry, with the facts it rests on.
#[model(
    name = "account.exception",
    description = "Accounting Exception",
    order = "score desc, impact desc, id desc",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    indexes = [
        ("_company_state", "(company_id, state)"),
        ("_move_state", "(move_id, state)"),
        ("_accepted", "(company_id, kind, accept_key) WHERE state = 'valid'")
    ],
    // a finding that was closed automatically frees its signature: the same mistake may return
    unique_indexes = [(
        "_live_signature",
        "(company_id, signature) WHERE state <> 'closed'",
        "This exception is already recorded."
    )]
)]
pub struct Exception {
    /// The document and the kind.
    #[field(char, compute = "_compute_display_name")]
    pub display_name: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        readonly = true,
        index = false,
        ondelete = "cascade",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    /// The company currency when the finding was made.
    #[field(
        many2one,
        comodel = "res.currency",
        readonly = true,
        index = false,
        string = "Currency"
    )]
    pub currency_id: Option<RecId>,
    #[field(
        selection,
        selection = [
            ("amount", "Unusual amount"),
            ("account", "Unusual account"),
            ("duplicate", "Possible duplicate"),
            ("bank", "Vendor bank account changed"),
        ],
        required = true,
        readonly = true,
        string = "Type"
    )]
    pub kind: Option<Arc<str>>,
    #[field(
        selection,
        selection = [
            ("open", "To review"),
            ("corrected", "Corrected"),
            ("valid", "No action needed"),
            ("closed", "Closed automatically"),
        ],
        required = true,
        readonly = true,
        default = "open",
        string = "State"
    )]
    pub state: Option<Arc<str>>,
    #[field(
        selection,
        selection = [("high", "High"), ("medium", "Medium"), ("low", "Low")],
        required = true,
        readonly = true,
        string = "Confidence"
    )]
    pub confidence: Option<Arc<str>>,
    /// 0 to 100; the confidence follows from it.
    #[field(integer, readonly = true, string = "Score")]
    pub score: i32,

    #[field(
        many2one,
        comodel = "account.move",
        required = true,
        readonly = true,
        index = false,
        ondelete = "cascade",
        string = "Document"
    )]
    pub move_id: Option<RecId>,
    /// The line the finding is about. For a bill line split over dimensions it is the line of the
    /// bill, which stays when the bill is reset to draft.
    #[field(
        many2one,
        comodel = "account.move.line",
        readonly = true,
        ondelete = "set null",
        string = "Journal Item"
    )]
    pub move_line_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.journal",
        readonly = true,
        index = false,
        string = "Journal"
    )]
    pub journal_id: Option<RecId>,
    #[field(
        selection,
        selection = [
            ("entry", "Journal Entry"),
            ("out_invoice", "Customer Invoice"),
            ("out_refund", "Customer Credit Note"),
            ("in_invoice", "Vendor Bill"),
            ("in_refund", "Vendor Credit Note"),
            ("out_receipt", "Sales Receipt"),
            ("in_receipt", "Purchase Receipt"),
        ],
        readonly = true,
        string = "Document Type"
    )]
    pub move_type: Option<Arc<str>>,
    /// The accounting date of the entry.
    #[field(date, readonly = true, string = "Date")]
    pub date: Option<Date>,
    /// The month of the date, as `YYYY/MM`.
    #[field(char, readonly = true, string = "Period")]
    pub period: Option<Arc<str>>,
    /// The company the partner belongs to, not one of its contacts.
    #[field(many2one, comodel = "res.partner", readonly = true, string = "Partner")]
    pub partner_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.account",
        readonly = true,
        index = false,
        string = "Account"
    )]
    pub account_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "product.product",
        readonly = true,
        index = false,
        string = "Product"
    )]
    pub product_id: Option<RecId>,

    /// The amount of the line, or of the document.
    #[field(
        monetary,
        currency_field = "currency_id",
        readonly = true,
        string = "Amount"
    )]
    pub amount: Decimal,
    #[field(
        monetary,
        currency_field = "currency_id",
        readonly = true,
        string = "Usual Amount"
    )]
    pub expected_amount: Decimal,
    #[field(
        monetary,
        currency_field = "currency_id",
        readonly = true,
        string = "Potential Impact",
        help = "Unusual amount: the difference from the usual amount. Unusual account: the amount \
                on that account. Possible duplicate: the total of the later document. Vendor bank \
                account changed: what is still to pay on the bill."
    )]
    pub impact: Decimal,
    #[field(
        many2one,
        comodel = "account.account",
        readonly = true,
        index = false,
        string = "Usual Account"
    )]
    pub expected_account_id: Option<RecId>,
    /// The earlier document that looks the same.
    #[field(
        many2one,
        comodel = "account.move",
        readonly = true,
        ondelete = "set null",
        string = "Other Document"
    )]
    pub related_move_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner.bank",
        readonly = true,
        index = false,
        ondelete = "set null",
        string = "Bank Account"
    )]
    pub partner_bank_id: Option<RecId>,
    /// Whether the document names the bank account. If not, a payment of it can still choose it.
    #[field(boolean, readonly = true, string = "Recipient Bank of the Document")]
    pub bank_named: bool,
    #[field(char, readonly = true, string = "New Account Number")]
    pub bank_number: Option<Arc<str>>,
    /// Empty for an account that was added, or that changed before the check first read it.
    #[field(char, readonly = true, string = "Previous Account Number")]
    pub bank_previous: Option<Arc<str>>,
    #[field(datetime, readonly = true, string = "Changed On")]
    pub changed_on: Option<DateTime>,
    #[field(
        many2one,
        comodel = "res.users",
        readonly = true,
        index = false,
        string = "Changed By"
    )]
    pub changed_by: Option<RecId>,
    /// What the entries used for the comparison have in common with this one.
    #[field(
        selection,
        selection = [
            ("partner_product", "Partner and product"),
            ("product", "Product"),
            ("partner", "Partner"),
            ("journal", "Journal and account"),
        ],
        readonly = true,
        string = "Compared With"
    )]
    pub basis_level: Option<Arc<str>>,
    #[field(integer, readonly = true, string = "Entries Used")]
    pub basis_count: i32,
    #[field(date, readonly = true, string = "Entries Since")]
    pub basis_from: Option<Date>,
    /// How many times the usual amount the amount is.
    #[field(float, digits = (16, 4), readonly = true, string = "Factor")]
    pub ratio: Decimal,
    /// The spread of the usual amounts, on the logarithmic scale the check compares on.
    #[field(float, digits = (16, 6), readonly = true, string = "Spread")]
    pub sigma: Decimal,
    /// The compared value: a price for each unit, or an amount.
    #[field(float, digits = (16, 6), readonly = true, string = "Compared Value")]
    pub measure: Decimal,
    /// What a reviewer accepts together with this one.
    #[field(char, readonly = true)]
    pub accept_key: Option<Arc<str>>,
    /// What makes two findings the same one.
    #[field(char, required = true, readonly = true)]
    pub signature: Option<Arc<str>>,

    /// The latest note of the review.
    #[field(text, readonly = true, string = "Note")]
    pub note: Option<Arc<str>>,
    /// Empty when the check closed the finding itself.
    #[field(
        many2one,
        comodel = "res.users",
        readonly = true,
        index = false,
        string = "Reviewed By"
    )]
    pub reviewed_by: Option<RecId>,
    #[field(datetime, readonly = true, string = "Reviewed On")]
    pub reviewed_on: Option<DateTime>,
    #[field(
        one2many,
        comodel = "account.exception.event",
        inverse_name = "exception_id",
        readonly = true,
        copy = false,
        string = "History"
    )]
    pub event_ids: Vec<RecId>,

    /// The finding in a few words, for a list.
    #[field(char, compute = "_compute_texts", string = "Why")]
    pub reason: Option<Arc<str>>,
    /// The finding in full sentences.
    #[field(text, compute = "_compute_texts", string = "Summary")]
    pub summary: Option<Arc<str>>,
}

/// What happened to a finding, one row for each step; rows are only ever added.
#[model(
    name = "account.exception.event",
    description = "Accounting Exception History",
    order = "date desc, id desc",
    rec_name = "action",
    company_access = parent(edge = "exception_id")
)]
pub struct Event {
    #[field(
        many2one,
        comodel = "account.exception",
        required = true,
        readonly = true,
        ondelete = "cascade",
        string = "Exception"
    )]
    pub exception_id: Option<RecId>,
    #[field(
        selection,
        selection = [
            ("detected", "Detected"),
            ("updated", "Updated"),
            ("corrected", "Marked as corrected"),
            ("no_action", "No action needed"),
            ("reopened", "Reopened"),
            ("closed", "Closed automatically"),
            ("note", "Note added"),
        ],
        required = true,
        readonly = true,
        string = "Action"
    )]
    pub action: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.users",
        readonly = true,
        index = false,
        string = "User"
    )]
    pub user_id: Option<RecId>,
    #[field(datetime, required = true, readonly = true, string = "Date")]
    pub date: Option<DateTime>,
    #[field(text, readonly = true, string = "Note")]
    pub note: Option<Arc<str>>,
}

/// The verified number, holder and owner of a bank account, and a change nobody verified yet. The
/// entity is the commercial partner of the owner: accounting goes by it to say whose account it
/// is, and it changes when the owner is filed under another contact. No access row: only the check
/// and the review use it.
#[model(
    name = "account.exception.bank",
    description = "Verified Vendor Bank Account",
    rec_name = "bank_id",
    company_access = direct(field = "company_id", branch = "exact", empty = "deny"),
    // the changes that wait, few among all the accounts
    indexes = [("_waiting", "(company_id, bank_id) WHERE changed_on IS NOT NULL")],
    constraints = [("_bank", "UNIQUE (company_id, bank_id)", "A bank account has one verified value in a company.")]
)]
pub struct VerifiedBank {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        readonly = true,
        index = false,
        ondelete = "cascade",
        string = "Company"
    )]
    pub company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner.bank",
        required = true,
        readonly = true,
        ondelete = "cascade",
        string = "Bank Account"
    )]
    pub bank_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner",
        readonly = true,
        index = false,
        string = "Partner"
    )]
    pub partner_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner",
        readonly = true,
        index = false,
        string = "Commercial Partner"
    )]
    pub entity_id: Option<RecId>,
    /// Without separators, in capitals. Empty for an account that was never verified.
    #[field(char, readonly = true, string = "Account Number")]
    pub number: Option<Arc<str>>,
    #[field(char, readonly = true, string = "Holder Name")]
    pub holder: Option<Arc<str>>,
    #[field(char, readonly = true, string = "Unverified Account Number")]
    pub pending_number: Option<Arc<str>>,
    #[field(char, readonly = true, string = "Unverified Holder Name")]
    pub pending_holder: Option<Arc<str>>,
    #[field(
        many2one,
        comodel = "res.partner",
        readonly = true,
        index = false,
        string = "Unverified Partner"
    )]
    pub pending_partner_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "res.partner",
        readonly = true,
        index = false,
        string = "Unverified Commercial Partner"
    )]
    pub pending_entity_id: Option<RecId>,
    /// Empty when nothing waits to be verified.
    #[field(datetime, readonly = true, string = "Changed On")]
    pub changed_on: Option<DateTime>,
    /// Who made the latest change of the values above.
    #[field(
        many2one,
        comodel = "res.users",
        readonly = true,
        index = false,
        string = "Changed By"
    )]
    pub changed_by: Option<RecId>,
    /// Everybody who was seen writing the account or moving its owner while the change waits.
    #[field(
        many2many,
        comodel = "res.users",
        check_company = false,
        readonly = true,
        copy = false,
        string = "Written By"
    )]
    pub writer_ids: Vec<RecId>,
}
