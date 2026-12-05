# Hornbill docs

## Architecture

- [00 System overview](architecture/00_system_overview.md): runtime, crates, request flow
- [01 Domain model](architecture/01_domain_model.md): ids, jobs, the project document
- [02 Data layer](architecture/02_data_layer.md): schema, conventions, sqlx
- [03 Job queue](architecture/03_job_queue.md): lifecycle, guarantees, SQL contract
- [04 API contract](architecture/04_api_contract.md): OpenAPI flow, errors, endpoints
- [05 Storage](architecture/05_storage.md): storage root, content addressing
- [06 Client fallback](architecture/06_client_fallback.md): server GPU vs browser

## Decisions

- [ADRs](decisions/README.md)

## Rules

- [Never do](guardrails/NEVER_DO.md) · [Always do](guardrails/ALWAYS_DO.md)

## Editor internals (inherited from OpenCut)

- [Actions](editor/actions.md) · [Keyframes](editor/keyframes.md) ·
  [Effects renderer](editor/effects-renderer.md) ·
  [Primitives vs domains](editor/primitives-vs-domains.md) ·
  [Countries search](editor/countries-search.md)
