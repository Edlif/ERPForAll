# Native ERPForAll MCP and Odoo Rust MCP

ERPForAll serves Streamable HTTP at `/erp/mcp` in the running ERP process. Discovery uses the installed registry and the caller's delegated scope. A model, field, report, or action mentioned below is available to a client only when the corresponding access checks pass. The reference is Odoo Rust MCP v0.3.33. [Reference release](https://github.com/rachmataditiya/odoo-rust-mcp/releases/tag/v0.3.33)

## Business operations

This matrix covers all 22 entries in the reference release's tool configuration, including tools gated by configuration. [Reference tool definitions](https://github.com/rachmataditiya/odoo-rust-mcp/blob/v0.3.33/config/tools.json)

| Odoo Rust MCP | Native entry point | Corresponding behavior |
|---|---|---|
| `odoo_list_models` | `erp_find_models` | Search the installed, permitted business catalog and follow its cursor. |
| `odoo_get_model_metadata` | `erp_describe_model` | Discover usable field names, types, relations, selection values and operations for the model. |
| `odoo_check_access` | `erp_has_access` | Ask about an operation or a set of record IDs under the delegated identity. The eventual call checks authorization again. |
| `odoo_search` | `erp_search` | Find record IDs with an authorized domain and bounded page. |
| `odoo_search_read` | `erp_search_read` | Search and return an explicit selection of fields in one call. |
| `odoo_read` | `erp_read` | Read selected fields for specified IDs. |
| `odoo_count` | `erp_search_count` | Count matching records visible to this caller. |
| `odoo_read_group` | `erp_read_group` | Group validated dimensions and measures using the native ORM. |
| `odoo_name_search` | `erp_name_search` | Look up records by display name. |
| `odoo_name_get` | `erp_read` | Read the catalog-declared naming field when available. Formatted display labels can differ from the plain name. |
| `odoo_default_get` | `erp_default_get` | Obtain defaults for explicitly requested fields. |
| `odoo_onchange` | `erp_onchange` | Simulate supported, declared form changes. |
| `odoo_create` | `erp_create` | Create a record on a model that opts into creation. |
| `odoo_create_batch` | `erp_create` | Submit several value maps in one transaction. |
| `odoo_update` | `erp_write` | Change declared writable fields on selected records. |
| `odoo_copy` | `erp_copy` | Copy one eligible record with permitted defaults. |
| `odoo_delete` | `erp_unlink` | Request deletion on an opted-in model subject to policy. |
| `odoo_workflow_action` | `erp_find_actions`, `erp_run_action` | Discover the exact qualified action and argument schema, then invoke it. |
| `odoo_execute` | `erp_run_action` and published qualified tools | The callable surface consists of registered and authorized actions. |
| `odoo_generate_report` | `erp_list_reports`, `erp_prepare_report` | Discover a permitted report, then prepare an authenticated ERP link and MCP PDF resource. |
| `odoo_database_cleanup` | ERP operator tooling | Database maintenance belongs to operators. |
| `odoo_deep_cleanup` | ERP operator tooling | System-wide destructive maintenance belongs to operators. |

The authorization policy applies to generic business operations and qualified actions. The underlying model, method, field, company and record checks still apply when a caller knows a name or URI from elsewhere. Individual addons declare their MCP business models and field projections. The authenticated client can use the returned source context to interpret filtering and pagination.

## Prompts and resources

| Odoo Rust MCP prompt | Native guide | What the guide grounds in ERP |
|---|---|---|
| `odoo_common_models` | `discover_schema` | The current installed, authorized catalog. |
| `odoo_field_types` | `discover_schema`, `trace_relations` | Actual types, choices and relationship targets. |
| `odoo_domain_filters` | `find_records` | The model, selected fields, filter and page. |
| `odoo_workflow_states` | `run_workflow` | Available actions, schemas, retry keys and approval state. |
| `odoo_read_group` | `analyze_groups` | Grouping dimensions, measures, currencies and units. |
| `odoo_context` | `verify_scope` | Company and access scope for the executed query. |
| `odoo_api_tips` | `discover_schema`, `find_records`, `print_report` | Discovery, bounded reads and authenticated report retrieval. |

The seven reference prompt definitions are versioned with the release. ERPForAll also publishes the catalog at `erp://catalog/models`, per-model schema at `erp://model/{model}`, and report resources for eligible reports. Use the URI returned by `erp_prepare_report` when reading a PDF. The MCP resource checks the compiled template against each model’s business fields and the caller’s access to related records. Templates that need unprojected fields, dynamic helpers, display labels or binary content can still be printed through the authenticated ERP link when the user has access. [Reference prompt definitions](https://github.com/rachmataditiya/odoo-rust-mcp/blob/v0.3.33/config/prompts.json)

## Benchmark protocol

The runner sends authenticated MCP requests to two loopback endpoints using the same Python 3.11+ standard-library HTTP client. Each fixture contains 256 active `res.partner` records named `MCP comparison 0001` through `MCP comparison 0256`. Even suffixes have city `Benchmark North`, odd suffixes `Benchmark South`. Seed a separate database for each ERP. Company access on both credentials must include the fixture.

| Workload | Observable result checked before accepting each timing |
|---|---|
| Discover model | A bounded catalog search contains the technical model `res.partner`. |
| Describe model | The exact model description contains both `name` and `city`. The two catalogs expose different total field counts. |
| Search and read | The first ten names and cities match in name order. |
| Count | The matching domain contains exactly 256 records. |
| Aggregate | Grouping by city yields exactly two groups, each containing 128 records. |

On Odoo Enterprise 20 the reference's dedicated `odoo_read_group` sends the legacy `fields` parameter. Odoo rejected it with HTTP 422 during preflight. The timed comparison uses the reference's opt-in `odoo_execute` to call the public `formatted_read_group` with `aggregates`. Both sides perform the same grouped read in one MCP request. The disposable reference instance enables the generic execution tool for this comparison.

**First use** measures the first call of each workload on an independently started MCP process after its handshake. The reference Odoo application, PostgreSQL and OS caches stay running. The five workload types execute in table order, so the later operations can use initialization done by an earlier one. **Warm** measurements reuse the last pair of listeners after three unmeasured rounds. Application order alternates at each workload and trial. Recorded time runs from dispatch to decoded tool result. Fixture setup, MCP initialization, correctness checks and teardown are outside that interval. p95 uses nearest rank. Throughput is completed sequential operations per second at a single client, calculated over measured request time. The request counter covers MCP tool requests across the client boundary.

### Measurement status

The official SDK completed the business-operation and PDF checks on 1 December 2026. In the comparison fixture, the first additional ERPForAll process returned HTTP 503 during readiness checks and timed out after 90 seconds. No paired timings were collected. The comparison is on hold.

### Reproduce

Use fresh MCP processes that have received no business calls. Supply at least three distinct listener URLs for each server, listed in corresponding trial order. All processes for one ERP can share its disposable dataset. The example's `tokenFile` entries refer to private files outside the repository. The runner writes a report only after every workload passes its fixture check.

```json
{
  "erp": {
    "freshEndpoints": ["http://127.0.0.1:18101/erp/mcp", "http://127.0.0.1:18102/erp/mcp", "http://127.0.0.1:18103/erp/mcp"],
    "tokenFile": "/private/erp-benchmark-token"
  },
  "odoo": {
    "freshEndpoints": ["http://127.0.0.1:18201/mcp", "http://127.0.0.1:18202/mcp", "http://127.0.0.1:18203/mcp"],
    "tokenFile": "/private/odoo-benchmark-token",
    "instance": "fixture"
  },
  "repeats": 20,
  "environment": {"host": "Describe CPU, memory, runtime versions and build profiles"},
  "output": "/private/mcp-comparison.json"
}
```

```shell
python3 scripts/benchmark-mcp.py /private/fixture.json
```

To seed a fresh Odoo comparison database, run the following in its authenticated Odoo shell. The MCP measurement credential needs one-company partner read access and read access to the matching catalog rows. The fixture owner seeds the data before timing.

```python
assert env.cr.dbname.startswith("odoo_mcp_bench_")
partners = env["res.partner"]
assert not partners.search_count([("name", "like", "MCP comparison ")])
partners.create([
    {"name": f"MCP comparison {i:04}", "city": "Benchmark North" if i % 2 == 0 else "Benchmark South",
     "company_id": env.company.id, "active": True}
    for i in range(1, 257)
])
env.cr.commit()
```

Alternatively, the existing Rust integration fixture can seed the ERP partners, issue a temporary read key and start fresh candidate listeners on dynamically allocated loopback ports. Supply a manifest with the `odoo`, `repeats`, `environment` and `output` entries above. The SDK acceptance suite runs before the benchmark and the fixture revokes the key after measurement.

```shell
ERP_TEST_MCP_SDK=1 ERP_TEST_MCP_BENCHMARK=/private/fixture.json \
  cargo test -p erp-cli --test human_attachment_content the_content_route_serves_readers
```
