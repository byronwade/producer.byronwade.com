# Producer research budget policy

**Maturity:** Experimental

## Current authorizations

Remaining live allowance is **zero**. No provider call, spending allowance,
credit usage, or external compute purchase is authorized by this repository.

## V1 local accounting (synthetic test units)

The default V1 database (`research/.state/research.sqlite`) has no active
policy. Explicit approval requires all six positive integer ceilings (`month`,
`day`, `investigation`, `planner`, `solver`, `reviewer`, each `<= 10^9`) and
offline fixture routes (`mock-small`, `mock-large`). Unknown or interrupted
reservations stay charged at maximum. `emergency` revokes policy immediately
without erasing charges.

## Isolated one-shot provider slot

`research/release/openai_check.py` enforces a single durable lifetime slot
(`id CHECK(id=1)`) across all five ceilings (`month`, `day`, `investigation`,
`role`, `request`) in integer USD nanodollars (`1 USD = 10^9 nanodollars`).
Requires `project_name == "Producer-Research"`, owner-verified eligibility,
free input token counting, standard pricing, and no overages.

## Assisted ledger ceilings

`research/assisted/` enforces per-request, request-count (`1..7`),
per-study lifetime, rolling 24-hour daily, and rolling 31-day global/role
ceilings in integer USD nanodollars, bounded at `$160` inside a `$180`
envelope (`$20` reserve). Disputed settlements and unresolved holds freeze
subsequent spending. Offline `PROD-INV-0004` phases enforce `api_requests == 0`
and `external_spend_usd == 0`.
