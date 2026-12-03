"""Execute in an Odoo 16 or 20 Enterprise payroll shell connected to a disposable payrollbench_* database."""
import os
import subprocess
import sys

sys.path.insert(0, os.path.abspath("scripts/benchmarks/payroll"))
import fixture
from odoo import release

major = release.version_info[0]
if major not in (16, 20):
    raise ValueError(f"Unsupported Odoo payroll benchmark version: {major}")

if not env.cr.dbname.startswith("payrollbench_"):
    raise ValueError("Choose a disposable payrollbench_* database")
env = env(context={**env.context, "tracking_disable": True, "mail_create_nolog": True})
company = env.company
Model = env.__getitem__
if Model("hr.payroll.structure").search_count([("code", "=", fixture.PREFIX)]):
    raise ValueError("This benchmark tag already exists in this database")
structure_type = Model("hr.payroll.structure.type").create({"name": fixture.PREFIX, "country_id": company.country_id.id})
structure = Model("hr.payroll.structure").create({"name": fixture.PREFIX, "code": fixture.PREFIX,
    "type_id": structure_type.id, "rule_ids": [], "use_worked_day_lines": False})
structure_type.default_struct_id = structure
category = Model("hr.salary.rule.category").create({"name": fixture.PREFIX, "code": "BENCH"})
rule_vals = []
for position, (code, kind, value) in enumerate(fixture.rules(), 1):
    vals = {"name": code, "code": code, "sequence": position, "condition_select": "none"}
    if major == 20:
        vals.update(struct_ids=[(6, 0, [structure.id])], category_ids=[(6, 0, [category.id])])
    else:
        vals.update(struct_id=structure.id, category_id=category.id)
    if kind == "fixed":
        vals.update(amount_select="fix", amount_fix=value)
    else:
        wage = "version.wage" if major == 20 else "contract.wage"
        subtotal = "categories['BENCH']" if major == 20 else "categories.BENCH"
        expression = wage if kind == "wage" else subtotal if kind == "net" else f"{wage} * {value} / 100"
        vals.update(amount_select="code", amount_python_compute="result = " + expression)
    rule_vals.append(vals)
Model("hr.salary.rule").create(rule_vals)
people = [{"name": f"{fixture.PREFIX}{i:05}", "company_id": company.id} for i in range(fixture.COUNT)]
if major == 20:
    for i, person in enumerate(people):
        person.update(date_version=fixture.START, contract_date_start=fixture.START, wage=fixture.salary(i),
                      structure_type_id=structure_type.id)
employees = Model("hr.employee").create([row.copy() for row in people])
if major == 20:
    version_ids = employees.mapped("version_id").ids
else:
    versions = Model("hr.contract").create([{"name": person["name"], "employee_id": employee.id,
        "company_id": company.id, "date_start": fixture.START, "wage": fixture.salary(i),
        "state": "open", "structure_type_id": structure_type.id}
        for i, (person, employee) in enumerate(zip(people, employees, strict=True))])
    specs = [{"name": person["name"], "employee_id": employee.id, "contract_id": version.id,
              "date_from": fixture.START, "date_to": fixture.END, "struct_id": structure.id,
              "company_id": company.id}
             for person, employee, version in zip(people, employees, versions, strict=True)]
env.cr.commit()
indices = {employee.id: i for i, employee in enumerate(employees)}


# An independent database-wide counter makes the measurement comparable with the JSON-2 driver.
def database_statements():
    query = """SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements
               WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
                 AND query NOT LIKE '%pg_stat_statements%'"""
    return int(subprocess.check_output(["psql", "-X", "-At", "-v", "ON_ERROR_STOP=1",
                                       "-d", env.cr.dbname, "-c", query], text=True))


samples = []
print(f"Benchmark prepared for {fixture.COUNT} employees", flush=True)
for i in range(fixture.REPEATS):
    header = {"name": f"{fixture.PREFIX}{i+1}", "date_start": fixture.START,
              "date_end": fixture.END, "company_id": company.id}
    if major == 20:
        header.update(structure_id=structure.id, version_ids=[(6, 0, version_ids)])
    run = Model("hr.payslip.run").create(header)
    env.cr.commit()
    env.invalidate_all()
    db_count = database_statements() if os.environ.get("PAYROLL_BENCH_PG_STATS") == "1" else None
    count = env.cr.sql_log_count
    with fixture.timed_sample(env.cr.dbname, application_pid=os.getpid()) as timing:
        if major == 20:
            run.action_open_payslips()
        else:
            slips = Model("hr.payslip").create([{**row, "payslip_run_id": run.id} for row in specs])
            slips.compute_sheet()
        env.cr.commit()
    seconds = timing["seconds"]
    cursor_count = env.cr.sql_log_count - count
    queries = database_statements() - db_count if db_count is not None else cursor_count
    env.cr.execute("""SELECT s.employee_id,l.code,l.total FROM hr_payslip_line l
                      JOIN hr_payslip s ON l.slip_id=s.id WHERE s.payslip_run_id=%s""", (run.id,))
    lines = [(indices[employee], code, amount) for employee, code, amount in env.cr.fetchall()]
    env.cr.execute("SELECT employee_id,net_wage FROM hr_payslip WHERE payslip_run_id=%s", (run.id,))
    checksum = fixture.verify(lines, {indices[e]: n for e, n in env.cr.fetchall()})
    samples.append({**timing, "sql_statements": queries, "cursor_statements": cursor_count, "digest": checksum})
    print(f"Sample {i+1}: {seconds:.3f}s, {queries} statements, {checksum[:12]}", flush=True)
fixture.report(f"Odoo {major} Enterprise hr_payroll", samples)
