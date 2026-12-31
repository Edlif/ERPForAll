---
schema: 1
id: user/crm-leads-and-pipeline
title: "CRM Leads, Pipeline, Opportunities, Forecasting, and Quotations"
description: "Capture and score inbound leads from CRM Overview, manage opportunities across pipeline stages, configure assignment and scoring rules, track forecasts and quotas, and convert deals into Sales Quotations."
audience: "functional"
kind: "task"
module: "crm"
version: "next"
lang: "en"
models: []
rpc: []
spec_ids: []
---
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# CRM Leads, Pipeline, Opportunities, Forecasting, and Quotations

The **CRM** application (`crm` and `sale_crm`) manages your pre-sales funnel from first inbound enquiry to won quotation: capturing leads from **CRM Overview**, qualifying and scoring opportunities across configurable pipeline stages, tracking sales quotas and conversion reports, and generating **Sales Quotations** directly from an opportunity.

<a id="before-starting"></a>
## Prerequisites and Roles

* **Salesperson (`sales_team.group_sale_salesman`)**: Opens **CRM Overview**, submits leads, manages assigned leads and opportunities across pipeline stages, links **Business Accounts** and **Contacts**, and creates quotations from deals.
* **Sales Manager (`sales_team.group_sale_manager`)**: Configures **Pipelines**, **Stages**, **Sales Teams**, **Loss Reasons**, **Assignment and Scoring Rules**, and **Sales Quotas** under **CRM → Configuration**, and reviews team-wide forecast and conversion reports.

<a id="crm-overview-and-submit-lead"></a>
## Starting from CRM Overview and Submitting Leads

Clicking **CRM** in the sidebar opens **CRM Overview** (`CRM → Overview`), giving every salesperson an operational landing dashboard:

1. Review live summary cards for **Open leads**, **Open opportunities**, and **Follow-ups due**, alongside **Pipeline by stage** counts per sales pipeline and **My follow-ups**.
2. Click **+ Submit Lead** directly in the **CRM Overview** header to open the **Submit Lead** modal wizard without leaving the dashboard:
   * Enter **Enquiry or lead name**, optional **Business Name**, **Contact Name**, **Email**, and **Phone**.
   * Verify **Company**, choose **Source**, **Region**, and **Next Step**, and put the text of the enquiry in **Internal Notes**. Then click **Submit Lead**.
3. ERPForAll creates the lead immediately, evaluates active **Assignment and Scoring Rules** to calculate its **Lead Score** and assign the right **Sales Team**, and updates the dashboard counters. A **Source** that has the name of an existing campaign source also counts under it in **Campaign Attribution**.

![CRM Overview brings together open lead and opportunity counters, pipeline stage summaries, personal follow-ups, and one-click lead submission.](../assets/user-manual/sales/crm-overview.webp)

<a id="pipeline-and-opportunities"></a>
## Qualifying Leads and Managing the Pipeline

1. Open **CRM → Leads** to triage incoming enquiries by **Lead Score**, **Source**, **Sales Team**, and **Next Activity**. Convert a qualified enquiry into an opportunity so it enters the sales funnel. The list opens with the **Open** filter; choose **Lost** to find a lost lead and reopen it.
   * Record what you know before there is a customer: **Mobile** next to **Phone**, and the address, **Salutation**, **Job Title** and **Website** on the **Contact Details** tab. **Priority** marks what to do first. It does not change the **Lead Score** or the assignment. The **High Priority** filter finds the leads marked High or Urgent.
   * **Qualify** gives these details to a new customer. **Create Business Customer** creates the company and, when a contact name is given, its contact person. The company, and the contact person when there is one, get the email, phone and address of the lead, so a quotation to the company has a recipient. The company also gets the website, and the person the mobile number, job title and salutation. Without a contact person the company gets the mobile number; job title and salutation stay on the opportunity. **Use Existing Customer** never changes the contact: the details stay on the opportunity. Later edits on the **Contact Details** tab do not change the customer.
   * **Qualify** proposes an existing contact with the same email, or with the phone or mobile number of the lead.
2. Open **CRM → Pipeline** (or **CRM → All Opportunities**) to manage active deals across **Kanban**, **List**, **Pivot**, and **Graph** views:
   * Track **Expected Revenue**, **Probability**, **Stage** (for example, *Prospecting*, *Qualification*, *Proposal*, *Negotiation*), **Expected Close**, and **Salesperson**.
   * Link each deal to a **Business Account** (**CRM → Business Accounts**) and individual **Contacts** (**CRM → Contacts**) so every quotation and invoice shares clean master data.
   * Keep the enquiry text and what you learned about the need in **Internal Notes**, the first tab of a lead and of an opportunity. The notes stay with the record when a lead is qualified. A quotation does not copy them, so the customer does not see them.
   * A salesperson who is given a lead or opportunity follows it from then on and finds *Assigned to you* with its name in their notifications, unless they took it themselves. This also applies to a lead that an assignment rule gives them. Leads from an imported file, and the leads of one change to more than 4096 leads, get their follower without a notification for each one. The former salesperson stops following, unless they may see all leads.
   * Use **Chatter** and **Activities** on any lead or opportunity to log call notes, schedule follow-ups, and attach proposals (supporting streaming HTTP uploads up to 128 MiB).
   * Use **Actions → Duplicate** to prepare a similar deal. The copy is open in the first stage of the pipeline and has the same customer, contacts, deal amount and internal notes, without the outcome of the original.
   * **Mark Won** and **Mark Lost** leave the deal in the stage where it was decided. The outcome is separate from the stage, so there is no stage for won deals. **Pipeline** opens with the **Open** filter, which hides closed deals. Choose **Won** to show the won deals as well, in the stage where each was won, and remove **Open** to see only them. A closed deal cannot be dragged to another stage; use **Reopen** first. For one column per outcome, remove the filters and use **Group By → Outcome**. A favorite that you saved as your default search replaces the **Open** filter: include **Open** in it to keep closed deals out.
   * **CRM → Reporting → Pipeline Analysis** counts open, won and lost deals by stage, so you can see where deals are decided.
3. Ask a **Sales Manager** to delete duplicate, test or spam records, so that they do not count in the conversion and win rates. A won opportunity must be reopened first, and one with quotations or orders cannot be deleted: mark it **Lost**.
4. **Mark Lost** opens a dialog: choose a **Loss Reason** from the list and add a note if you want to explain it. The **Outcome** tab then shows the **Loss Reason**, which you can search and group by, and the **Closing Reason**, the text of the reason and note at that time. To correct a reason, use **Reopen** and mark the deal lost again; it then closes on the new date. Deals that were lost before the list existed keep their text and have no **Loss Reason**.
5. A won or lost opportunity keeps what it was decided on: customer, pipeline, stage, deal currency and amount, expected revenue, probability, forecast category and **Expected Close**. Everything else stays editable, such as **Next Step**, **Internal Notes**, contact roles, tags and fields added by other apps, and the closing date does not move. A **Sales Manager** can also correct the **Sales Team** and salesperson of a won opportunity: the credit moves to them, and the closing date and won amount stay. Any other correction needs **Reopen**, which makes the next win count on its own date.

![The CRM Pipeline tracks open deals, customers, stages, expected revenue, closing dates, and deal state across list and kanban views.](../assets/user-manual/sales/crm-pipeline.webp)

<a id="quotations-from-opportunities"></a>
## Creating Sales Quotations from Opportunities

When `sale_crm` is installed, salespeople convert active opportunities directly into commercial quotes:

1. Open an opportunity in **CRM → Pipeline** (or **All Opportunities**) and click **New Quotation**.
2. ERPForAll opens a new **Sales Quotation** with the opportunity's customer, company, sales team, and salesperson filled in. It is stored, gets its number, and appears on the opportunity when you **Save** it. If you leave without changing anything, or choose **Discard**, nothing is stored.
3. Add product lines, apply pricelists or quotation templates, and confirm the order when won (see [Sales Quotations, Order Fulfillment, Invoicing, and Returns](work-with-customers.md)).
4. Return to the opportunity at any time to monitor linked quotations via its smart button and mark the deal **Won**, or **Lost** with a **Loss Reason**. Confirming a linked quotation marks the deal **Won**, also when it was **Lost** before.
5. A quotation keeps its salesperson when the opportunity is assigned to somebody else. Change the **Salesperson** on the quotation too if the new owner should continue with it; until then the previous one can still confirm or cancel it, and the deal follows.

<a id="rules-and-reporting"></a>
## Assignment Rules, Quotas, and CRM Reporting

* **Assignment and Scoring Rules** (**CRM → Configuration → Assignment and Scoring Rules**): Define ordered rules matching **Lead Source** and **Region** to assign leads automatically to a **Sales Team** and award **Score Points**. A rule applies to a lead without a **Sales Team** and salesperson; a lead that names a team is assigned only by the rules of that team.
* **Pipelines, Stages & Quotas** (**CRM → Configuration**): Customize **Pipelines**, **Stages**, **Sales Teams**, and periodic **Sales Quotas**.
* **Loss Reasons** (**CRM → Configuration → Loss Reasons**): Keep the list that salespeople choose from when a deal is lost. It is shared by all companies and starts with *Price*, *Competitor chosen*, *No budget*, *No response*, *Requirements not met*, and *Postponed*. Add, rename, and reorder reasons as you need; an upgrade does not change them back. A reason cannot be deleted: archive one that is no longer used, and the deals lost for it keep it.
* **CRM Reporting** (**CRM → Reporting**): Monitor commercial execution through **Sales Forecast**, **Quota Attainment**, **Pipeline Analysis**, **Sales Conversion**, **Lost Opportunities**, **Time in Stage**, and **Forecast Changes**. The pivot and graph of **Lost Opportunities** count the losses by **Loss Reason**. In the other lead and opportunity lists, use **Group By → Loss Reason**.

![Assignment and Scoring Rules automatically route incoming leads to sales teams and compute lead scores by source and region.](../assets/user-manual/sales/crm-lead-rules.webp)

<a id="troubleshooting"></a>
## Troubleshooting CRM Workflows

* **Lead Not Assigned Automatically**: Open **CRM → Configuration → Assignment and Scoring Rules**, confirm the rule is **Active**, and check its **Sequence**, **Match Lead Source**, and **Match Region** values. A lead that was created with a **Salesperson** or another **Sales Team** keeps them.
* **CRM Menu Missing**: Verify the `crm` (and `sale_crm`) addons are installed and that your user account holds at least the **Salesperson** role under **Settings → Users & Companies → Users**.
