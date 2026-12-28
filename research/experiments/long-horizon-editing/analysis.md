# Analysis plan (PROD-INV-0004)

**Maturity:** Design

Use exact integer counts and Python `Fraction` ratios for all mutation,
preservation, recall and false-rejection comparisons. Report paired effects
per task family with equal weighting, full range, and leave-one-family-out
sensitivity extrema.

Decision rules:
- One verified leaked state mutation on a rejected plan refutes the zero-leak
  safety claim within that scope.
- Report every abandoned, failed and timed-out task alongside successes.
- Keep latency summaries (median, p95, max) separate from correctness checks.
- Do not pool synthetic tasks with real media fixtures post hoc.
- Classify inconclusive whenever leave-one-family-out sensitivity crosses zero.
