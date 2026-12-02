# How Settings affects business workflows

An administrator can start with ordinary sales, purchasing, receipts and invoicing, then enable individual capabilities as operations grow. Existing installations keep their stored settings. Enabling a capability makes it available to users who already have the required access. It does not grant a new accounting, warehouse or purchasing role.

| Area | What the setting controls |
| --- | --- |
| Sales | Quotation templates, sales pricelists, manual discounts, margin display and online quotation requirements. Automatic invoicing and locking govern what happens on confirmation. An existing order keeps its agreed commercial amounts. Other applications can use a shared product pricelist independently of Sales. |
| Purchase | Purchase warnings require activation. Approval thresholds, order locking, billing control and receipt reminders govern their respective steps. Three-way matching and dropshipping follow the installed addons. |
| Inventory | Locations and routes, lots, packages, consignment, batch transfers, delivery signatures, labels and delivery-slip detail have separate purposes. Standard warehouse receipts and deliveries still use internal locations. Expiry detail on a delivery document also depends on the document company's policy. |
| Accounting | Controlling, fixed assets and construction in progress, budget availability control and consolidation have separate activation controls. Menus, reports and financial operations check the applicable feature. The active company controls cash-rounding configuration and vendor bill dimensions. Dimension master data is shared when either controlling or native bill dimensions is enabled. |
| Notes | Shared Notes controls the notes action and changes to notes. Administrators can turn it on again from Settings. |
| Project | Automatic stage copying and the default deadline affect new records. Users can still work with existing projects, tasks and stages. |
| AI | The settings entries link to providers, company routes, budgets and usage. Access follows the corresponding menu and role. |
| Framework and Reporting | Settings for job admission, approvals, attachments, printed reports, report limits and view sizing govern the corresponding operation or resource limit. Changing a limit does not remove the application from navigation. |

## Accounting settings that store preferences

The company accounting form identifies seven stored preferences whose processing is pending. These cover Anglo-Saxon accounting, cash-basis taxes, credit-limit enforcement, invoice totals in words, invoice QR codes, quick entry and automatic posting of vendor bills. Their saved values are visible read-only. Enabling cash-rounding configuration allows the maintenance of rounding rules. Applying these rules to the final invoice total needs a separate implementation.

## Adding a switch

Declare the source of activation in the addon that owns the workflow. Use a global boolean for a database-wide policy, a company boolean for a company-specific policy, or a Settings feature group for an internal feature. An addon installation switch follows the existing module lifecycle.

- Register menu, action and report external IDs with `erp_sdk::feature_gates!`. Gate an app-specific menu when other apps legitimately use the same action. Gate the action itself when a bookmark must also stop working.
- Apply `feature_setting`, `feature_group` or `feature_company_field` to the affected view elements. Keep role checks in `groups` and model access rules. A role and a feature are independent prerequisites.
- Check activation at the business operation that changes state. Cover direct RPC, imports and automated hooks where they enter that workflow. History, totals and already-posted documents need an explicit policy when activation changes.
- For a shared master, list its alternative prerequisites with `Feature::Any`. Check the company of a business document when processing it. Navigation uses the selected company.
- Exercise both switch positions, an old bookmark, an ordinary user, a manager, and a company change. Check that switching a feature off leaves the basic workflow usable and switching it on restores access under the original roles.
