---
schema: 1
id: user/accounting-exceptions
title: "Accounting Exceptions"
description: "Let an hourly check point out posted entries that may be wrong: an unusual amount or account, a vendor document entered twice, or a changed vendor bank account. Set the check up, review what it finds, and know what it does not find."
audience: "functional"
kind: "task"
module: "account_exceptions"
version: "next"
lang: "en"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Accounting Exceptions

Once an hour, ERPForAll reads the entries that were posted in a company and lists those that may be wrong, so that you can check them before you pay a bill or close the month. It compares each entry with the company's own history and shows the numbers behind every exception. No AI provider is involved.

**Nothing is blocked.** The check never changes, holds or posts a document, and posting does not wait for it. You can pay, reconcile and close a month while exceptions wait for a review.

<a id="before-starting"></a>
## Prerequisites

* **Addon**: An administrator installs **Accounting Exceptions** from Apps.
* **Background jobs**: The hourly check is a background job. Without a server that runs jobs, nothing is checked automatically. The administrator finds the setting in [How Settings affects business workflows](https://github.com/IndoERP/ERPForAll/blob/main/docs/feature-settings.md#accounting-exceptions).
* **Permissions**: What you can do depends on your accounting role.

| Role | What it allows |
| --- | --- |
| **Accounting Administrator** | Set the check up and change its settings |
| **Show Full Accounting Features** | Decide on exceptions, add notes and use **Check now** |
| **Show Accounting Features - Readonly** | Read exceptions and settings |

You see an exception only if you may read the entry it is about.

<a id="types"></a>
## What the Check Looks For

| Type | What it means | Potential impact |
| --- | --- | --- |
| **Unusual amount** | The price or amount of a line is far from what is usual. A line with a product is judged by its price for one unit, before the line discount. Any other line is judged by its amount. | The difference between the line and the usual amount for its quantity and discount |
| **Unusual account** | A line is posted to another account than similar lines, and this partner has not used that account before. | The amount posted to that account |
| **Possible duplicate** | A vendor bill, purchase receipt or vendor credit note has the same vendor, currency and total as one entered earlier, and the two are dated at most 31 days apart. | The total of the later document |
| **Vendor bank account changed** | A posted vendor bill or purchase receipt is not fully paid, and a bank account of its vendor has another number, holder name or partner, came with a contact that was filed under the vendor, or was added after the vendor had already sent a bill. | What is still to pay on the bill |

**Potential Impact** is an amount in the company currency. It means something different for each type, so add it up within one type only. One mistake can also appear under two types.

**Confidence** (**High**, **Medium** or **Low**) says how sure the check is that something is wrong. It says nothing about the size of the amount.

<a id="what-is-usual"></a>
### How the Check Knows What Is Usual

Amounts and accounts are compared with the posted lines of the same company from the last 400 days. The check needs at least eight comparable lines. Sales and purchases are kept apart, and an entry is never compared with itself. **Compared With** on an unusual amount names the lines that were used:

* **Partner and product**: lines of the same partner, product and account. If there are fewer than eight, the check uses **Product**: the same product and account for all partners. Quantities in different units are converted first.
* **Partner**: lines without a product, and journal entries with a partner, on the same account.
* **Journal and account**: journal entries without a partner, on the same side (debit or credit) of the account.

An unusual account is judged by the lines of the same product. Lines without a product are judged by the lines of the same partner, for a journal entry within the same journal.

A value that occurred several times before, such as the price of a second price list, is not reported. An entry that waits for a review, was marked as corrected or was taken back in full does not count as an example of what is usual. An accrual that is reversed in a later month does count.

A vendor charge that comes back is not a duplicate. Once a vendor has two documents of the same amount in the last six months, another one is reported only if it comes clearly sooner than they did. The second document of a new monthly charge is therefore reported once.

<a id="set-up"></a>
## Setting Up the Check

1. Open **Accounting → More → Configuration → Exception Detection** and click **New**. Each company has one record.
2. Fill the settings:

   | Setting | Meaning |
   | --- | --- |
   | **Check entries** | Turns the hourly check of this company on or off. |
   | **Check entries from** | Entries with an earlier accounting date are not checked. Two weeks ago is proposed. You can choose a date up to 92 days back, but not before the permanent lock date of the company. |
   | **Findings** | How far from the usual an amount or account must be. Start with **Fewer** and choose **Standard** or **More** when the list is under control. |
   | **Ignore below** | An exception with a smaller potential impact is not reported. With 0, every exception is reported. |
   | **Unusual amount**, **Unusual account**, **Possible duplicate**, **Vendor bank account changed** | Clear a type that you do not want to be checked. |
   | **Journals not checked** | Entries in these journals are left out, for example opening balances. |

3. Click **Save**. The next hourly check starts with the oldest entry in the period.
4. To start at once, click **Check now**. It checks up to 300 entries and says how many still wait. The hourly check continues with them.

An entry is read by the first hourly check that runs at least 15 minutes after it was posted. **Last checked** shows when the last check ran.

| Findings | An amount is reported from | An account is reported when the usual one has at least |
| --- | --- | --- |
| **Fewer** | 2 times the usual, or half of it | 97% of the similar lines |
| **Standard** | 1.5 times the usual, or two thirds of it | 90% of the similar lines |
| **More** | 1.35 times the usual, or three quarters of it | 80% of the similar lines |

The lower limit applies only to product prices. The amount must also lie clearly outside the normal spread of the earlier amounts. With **Fewer** and **Standard**, an account is reported only if similar lines never used it. **More** also reports an account that they rarely used. **Findings** has no effect on duplicates and bank accounts.

Changed settings apply to entries checked afterwards. To read the entries from the start again, choose an earlier date in **Check entries from**, or turn **Check entries** off, save, and turn it on again. Exceptions you decided on stay decided.

<a id="review"></a>
## Reviewing Exceptions

1. Open **Accounting → More → Exceptions → To Review**. The most certain exceptions come first, and **Why** gives the reason in a few words. The counters above the list show those with a high confidence, the possible duplicates and the changed bank accounts.
2. Open an exception and read the summary and the evidence. **Open document** opens the invoice, bill or journal entry. **Open other document** opens the earlier document of a possible duplicate. **Similar entries** lists the journal items that were compared, together with similar ones that do not count, such as those of a bill that was credited in full.
3. Decide with one of the buttons:

   | Button | When to use it | What it does |
   | --- | --- | --- |
   | **Mark as corrected** | The document was wrong. Correct it first in the usual way: reset it to draft where your company allows that, reverse it or issue a credit note. | Records your decision and an optional note. It does not change the document. |
   | **No action needed** | The document is right. | Asks why and records your answer. The check [learns from it](#what-it-learns). |
   | **Add note** | You have a question or a finding of your own. | Keeps the note. The exception stays in its state. |
   | **Reopen** | A decision was not right. | Puts the exception back in the list and withdraws what the check learned from it. |

To decide on several exceptions, select them in the list and choose **Actions → Mark as corrected** or **Actions → No action needed**. These actions ask for no note. The **History** tab of an exception keeps every step with its date, user and note.

Before you close a month, group **To Review** by **Company** or **Period** to see what is still open.

<a id="closed-automatically"></a>
### Exceptions the Check Closes Itself

An exception gets the state **Closed automatically** when there is nothing left to review:

* The document was reset to draft or canceled, or it was corrected, posted again and is no longer unusual.
* An invoice or bill was credited in full. A journal entry was reversed in full in the same month. If you reverse an accrual in the next month, its exception stays open because the first month is still wrong. An exception about a bank account closes only while the credit note is matched with the bill. If you remove the match, the bill can be paid again and is reported again.
* The other document of a possible duplicate was taken back.
* The bank account has its verified number, holder name and partner again, and this partner is filed under the same company as before.

**Accounting → More → Exceptions → All Exceptions** lists these and the ones you decided on. Use the filters **To review**, **Corrected**, **No action needed**, **Closed automatically** and **With note**.

<a id="on-the-document"></a>
### On the Document and in the Overview

A posted invoice, bill or journal entry shows a notice above its title while an exception waits for a review. For example:

> 1 exception to review. Line "Cleaning" is $ 1,300.00: 13 times the usual $ 100.00 for this vendor (16 entries). The entry is not blocked.

If there are several, the notice describes the most certain one. **View details** opens the list. The **Exceptions** button at the top of the form counts all exceptions of the document, including the ones that were decided or closed.

**Accounting → More → Exceptions → Overview** has a card for each company with the number and potential impact of each type. It also says when the company was last checked and, if the last check failed, why, so that you do not take an empty list for a good result. Click a figure to open the list. Click the card to open the settings and **Last checked**.

With the ERX app installed, **My work** shows the group **Exceptions to review**. It counts exceptions, and a document can have several.

<a id="confirm-bank-account"></a>
### Confirming a Changed Bank Account

1. Call or write to the vendor through a contact you already know. Do not use the phone number or address in the message that announced the change.
2. Compare the number the vendor gives you with **New Account Number** and **Previous Account Number** on the exception. The previous number is empty if the account is new or was changed before the check first read it.
3. If the account is right, click **No action needed** and write how you confirmed it. This verifies the account for the company and settles the other exceptions of the same change. It cannot be reopened. A later change raises a new exception.
4. If the account is wrong, do not pay to it. Put the previous values back, and the exceptions close automatically. Any other correction of the account is a new change that somebody has to confirm. An account that was added has no previous values, so correct it and have it confirmed. **Mark as corrected** is refused while the new values wait to be confirmed, because they are still on the account.

Nobody who wrote to the bank account while its change waits can confirm it, and neither can the user who filed its contact under another company. Another accountant must do that. The summary names the user who made the latest change.

The change is reported on every posted bill and purchase receipt of the vendor that is still to be paid, because you can choose any account of the vendor when you register a payment. The summary says whether the document names the changed account. The confidence is lower if the document names another active account. Choosing another **Recipient Bank** on the bill therefore does not close the exception. Until somebody confirms the change, each further bill of this vendor is reported too.

<a id="what-it-learns"></a>
## What "No Action Needed" Teaches the Check

| Type | What is no longer reported |
| --- | --- |
| **Unusual amount** | Values within 10% of the accepted one. With a product: the same product and account, for every partner. Without a product: the same partner and account. In a journal entry: the same journal, account and side. |
| **Unusual account** | This account for the same partner, whatever the product. |
| **Possible duplicate** | This pair of documents. They count as two real charges, so another document after the same number of days is taken as a recurring charge. |
| **Vendor bank account changed** | This account with its present number, holder name and partner, as long as the partner is filed under the same company. |

What you accept for sales does not count for purchases. The check learns only from exceptions that are in the state **No action needed** when it runs, so **Reopen** takes the lesson back.

Choose **No action needed** only when you know that the document is right. Otherwise the same mistake will not be reported next time. If you are not sure, add a note and leave the exception open.

<a id="not-detected"></a>
## What the Check Does Not Find

An empty list does not prove that the books are right. These cases are not reported:

* **Anything rare**: An amount or account with fewer than eight comparable lines in 400 days, such as a quarterly fee or a new product.
* **A wrong quantity or discount**: 100 pieces instead of 10 at the right price, or a wrong discount percentage.
* **A low amount without a product**: Only prices of products are reported when they are too low. Other lines are reported when they are too high.
* **A mistake that is already usual**: A wrong price that occurred several times before, or a wrong account that similar lines used before, for example before you set the check up. If the same wrong price is posted on many documents, only the first ones are reported. **Similar entries** also shows the others.
* **Older entries**: An entry dated before **Check entries from**, or more than 92 days ago, is not checked even if you post it today.
* **Other journals**: Entries in **Journals not checked**, and journal entries outside journals of the type **Miscellaneous**. Payments, bank entries and closing entries are not checked.
* **Corrections and taxes**: Full reversals, entries that were taken back in full, credit notes that only correct a price, returned lines on an invoice, and tax lines are not compared.
* **An account in a journal entry without a partner**: Its amount is checked, its account is not.
* **Some duplicates**: Customer documents are not checked for duplicates. A vendor document with another vendor, currency or total, or dated more than 31 days apart, is not recognized. Neither is a second copy that comes as late as the next charge would.
* **Some bank accounts**: The first account of a new vendor, added before its first bill, is taken as known. So is an account that was last changed before **Check entries from**, or whose contact was filed under the vendor before the check first read it. Do not rely on a bill in draft to count as an earlier bill: if the vendor's bill is reset to draft, the first account added for this vendor can be taken as known, even when the bill is posted again with that account. Every bank account is watched, also those of your own company and its employees, but a change shows only on the posted, unpaid vendor bills and purchase receipts that name the account or come from the partner it belongs to. A change of the account your customers pay to is not reported until there is such a document.
* **A bill whose contact moved to another company**: If the contact of an unpaid bill is filed under another company, the bill belongs to that company from then on and can be paid to that company's verified account. The check watches bank accounts and their owners, not the contact of a bill.
* **What happens between two checks**: The bank accounts are read once an hour. A bill that is paid before the next check is not reported, and neither is a change that is undone before it. If two people write to the same bank account or its contact within that hour, the check knows only the later one and does not keep the other from confirming the change.
* **Payments**: The check warns about a bill before it is paid. It does not look at a payment when it is made. Customer credit notes that you refund to a customer's bank account are not watched.
* **Other documents**: Drafts, orders and stock transfers are not checked.

<a id="troubleshooting"></a>
## Troubleshooting

* **Last checked is empty or old**: Click **Check now**. If that works but **Last checked** does not move by itself every hour, the server runs no background jobs for this check. Ask the administrator.
* **Last error is shown on the settings**: The last check of this company failed. The next hourly check tries again. Give the message to the administrator if it stays.
* **"A check is running, try again in a minute."**: The hourly check is reading this company at the moment.
* **Check now says that entries are still waiting**: It reads up to 300 entries at a time. Entries posted in the last 15 minutes also wait.
* **The first check finds too much**: Choose **Fewer**, raise **Ignore below**, or add journals with generated entries to **Journals not checked**. Then turn **Check entries** off, save, and turn it on again. The next checks read the entries again and close the exceptions that the new settings no longer report, except those about changed bank accounts. Of the rest, select those that are right and choose **Actions → No action needed**.
* **"You changed this bank account or its contact yourself."**: You did so while the change waited, even if somebody else wrote to the account later. Ask another accountant to confirm it with the vendor.
* **"This bank account still has values that nobody verified."**: You cannot mark such an exception as corrected. Put the previous values back, or let another accountant [confirm the new ones](#confirm-bank-account).
