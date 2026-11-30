# Vendor bill dimension posting

Run after database tests are released and before enabling native dimension posting broadly. The benchmark creates a separate disposable PostgreSQL database for each mode and split count. Use the same host, PostgreSQL 18 configuration and release build for both paths.

```sh
cargo test --release --locked -p erp-suite-expense --test expenses \
  ledger_dimension_bench::compare_ledger_fanout -- --ignored --exact --nocapture
```

Each scenario creates 250 bills of four expense items each, with department and project combinations. Fan-out is 1, 2, 5 and 20. Set `ERP_GL_BENCH_BILLS` from 20 to 10,000 to match branch volume. Bill creation and fixture installation are outside the timers. Posting uses the normal `action_post` path with committed batches of ten bills. The reporting timer includes the ORM call and transaction round trip. It compares grouping the baseline analytic postings with grouping the corresponding native GL journal items by department. Both queries are limited to the fixture cohort. Each sample checks the posting count and exact total expense. After three warm-ups, the runner takes thirty observations and reports their nearest-rank p95.

Capture the JSON result for each of the eight scenarios, alongside the revision, machine, database settings and bill count. Compare bills per second and report p95 in milliseconds at the same fan-out; assess both against the deployment's current reporting latency and posting volume before enabling the company setting.
