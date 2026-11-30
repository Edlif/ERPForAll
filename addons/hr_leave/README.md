# Leave

An internal user opens **Leave → My leave** to check available hours or start a request. Link the user to an active employee in the selected company. HR officers can submit on an employee’s behalf. Standard requests go to the linked manager. HR handles requests for an employee without a linked manager. A type requiring HR approval needs a different person to confirm the second step. Employees cannot approve their own requests.

## Configure working time and entitlements

1. In **Employees**, assign a working schedule to the employee. In **Leave → Weekly working intervals**, configure each working weekday, including gaps for unpaid breaks. The supplied Jakarta office schedule covers Monday–Friday from 08:00 to 12:00 and 13:00 to 17:00. Existing schedules with only average hours require an explicit pattern. An assigned shift overrides the weekly pattern for the local dates it covers, including overnight shifts.
2. Configure **Leave types** separately for each company. Annual leave, sick leave and unpaid leave are seeded in the main company. Select whether a type requires an allocation and an additional HR approver.
3. Under **Allocations and accruals**, enter the employee, type, inclusive validity dates, and number of minutes. A one-time grant vests on its start date. A monthly grant vests on the first day of each month. On January 1, unused monthly entitlement carries forward up to that grant’s configured cap before the January credit. The balance consumes the earliest-expiring grants first and excludes expired unused grants.

## Import holidays

An HR administrator opens **Leave → Import holidays**, chooses the company and optional work location, and selects an Indonesian government calendar or CSV source. Choose whether collective leave consumes an allocated leave type, **Preview rows**, then **Apply calendar**. Repeated imports skip identical entries. If an existing date has a different name, kind, or deduction policy, resolve the conflict before importing.

The 2026 and 2027 packages distinguish national holidays from collective leave and keep the decree reference on each imported record. [2026 decree](https://jdih.kemnaker.go.id/asset/data_puu/2025kb002.pdf) · [2027 decree](https://jdih.kemnaker.go.id/peraturan/detail/3089/keputusan-menteri-ketenagakerjaan-nomor-3-tahun-2026)

CSV accepts a header and up to 1,000 rows in this format:

```csv
date,kind,name
2027-04-09,local,"Office closure, Bandung"
```

## Request and review

Choose the date range, type, and unit. Full-day requests can span several dates. Half-day requests use half the scheduled working time, and hourly requests count only the intersection with working intervals. Select **Preview duration and balance** to see the minutes and excluded dates. **Submit request** checks the schedule and entitlement again. A manager opens **Leave → Approvals** or the **To review** queue in the Approvals app. Both open the same review. Use **Open document** to inspect the request, then approve or decline it with a reason. For a type with an additional HR review, the request stays pending until a different HR officer approves the second stage. The employee can use **Approval history** on the request to see the stages, reviewers and recorded decisions. Cancellation retains the history and releases the approved working intervals.

With Calendar installed, approved working intervals appear as **Unavailable** and holidays keep their names. The calendar feed omits the private reason and supporting document. With Timesheets installed, the week uses the same scheduled minutes, holidays, and approved absence when calculating remaining capacity.
