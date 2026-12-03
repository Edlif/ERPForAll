"""Execute in an Odoo 16 payroll shell connected to a disposable payrollbench_* database."""
import os
import sys
import time

sys.path.insert(0, os.path.abspath("scripts/benchmarks/payroll"))
import fixture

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
    vals = {"name": code, "code": code, "sequence": position, "struct_id": structure.id,
            "category_id": category.id, "condition_select": "none"}
    if kind == "fixed":
        vals.update(amount_select="fix", amount_fix=value)
    else:
        expression = ("contract.wage" if kind == "wage" else "categories.BENCH" if kind == "net"
                      else f"contract.wage * {value} / 100")
        vals.update(amount_select="code", amount_python_compute="result = " + expression)
    rule_vals.append(vals)
Model("hr.salary.rule").create(rule_vals)
employees = Model("hr.employee").create([{"name": f"{fixture.PREFIX}{i:05}", "company_id": company.id}
                                        for i in range(fixture.COUNT)])
contracts = Model("hr.contract").create([{"name": f"{fixture.PREFIX}{i:05}", "employee_id": employee.id,
        "company_id": company.id, "date_start": fixture.START, "wage": fixture.salary(i),
        "state": "open", "structure_type_id": structure_type.id}
    for i, employee in enumerate(employees)])
specs = [{"name": f"{fixture.PREFIX}{i:05}", "employee_id": contract.employee_id.id,
          "contract_id": contract.id, "date_from": fixture.START, "date_to": fixture.END,
          "struct_id": structure.id, "company_id": company.id} for i, contract in enumerate(contracts)]
env.cr.commit()
indices = {employee.id: i for i, employee in enumerate(employees)}
samples = []
print(f"Benchmark prepared for {fixture.COUNT} employees", flush=True)
for i in range(fixture.REPEATS):
    run = Model("hr.payslip.run").create({"name": f"{fixture.PREFIX}{i+1}", "date_start": fixture.START,
        "date_end": fixture.END, "company_id": company.id})
    env.cr.commit()
    env.invalidate_all()
    count = env.cr.sql_log_count
    start = time.perf_counter()
    slips = Model("hr.payslip").create([{**row, "payslip_run_id": run.id} for row in specs])
    slips.compute_sheet()
    env.cr.commit()
    seconds = time.perf_counter() - start
    queries = env.cr.sql_log_count - count
    env.cr.execute("""SELECT s.employee_id,l.code,l.total FROM hr_payslip_line l
                      JOIN hr_payslip s ON l.slip_id=s.id WHERE s.payslip_run_id=%s""", (run.id,))
    lines = [(indices[employee], code, amount) for employee, code, amount in env.cr.fetchall()]
    env.cr.execute("SELECT employee_id,net_wage FROM hr_payslip WHERE payslip_run_id=%s", (run.id,))
    checksum = fixture.verify(lines, {indices[e]: n for e, n in env.cr.fetchall()})
    samples.append({"seconds": seconds, "sql_statements": queries, "digest": checksum})
    print(f"Sample {i+1}: {seconds:.3f}s, {queries} statements, {checksum[:12]}", flush=True)
fixture.report("Odoo 16 hr_payroll", samples)
