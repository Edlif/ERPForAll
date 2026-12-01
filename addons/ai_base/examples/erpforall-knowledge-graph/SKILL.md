---
name: erpforall-knowledge-graph
description: Inspect visible ERP models and follow their record relationships.
phrases: ["kategori produk", "product category", "relasi", "model fields", "omzet"]
read_models: ["product.template"]
tools: ["describe_model", "read_relation"]
---
Inspect the installed model and its readable fields. Use the relation target returned by the ERP to follow the record under the current user's company and permissions. For a missing category use “Tanpa kategori”. Report an unavailable mapping separately and include only totals supported by the actual data.
