"""Independent arithmetic audit using raw trace transitions and exact rationals."""
from fractions import Fraction
from statistics import mean

from science import PROTOCOL, digest, encode, inputs, require


def audit(location, rows, finding):
    seeds = PROTOCOL["seeds"]
    require(len(rows) == len(seeds) + 1, "panel length")
    differences = []
    for i, row in enumerate(rows):
        base, changed = inputs(i, location)
        raw = row["raw"]
        require(raw["sha256"] == [digest(encode(base).encode()), digest(encode(changed).encode())],
                "independent input mismatch")

        def check_trace(plan, key):
            trace = raw[key]
            require(trace["direct"] == trace["replay"], "independent replay mismatch")
            prev = trace["init"]
            leaked = 0
            failed = False
            for idx, (step, ok, mutated, sha_val) in enumerate(trace["direct"]):
                require(step == idx and int(sha_val != prev) == mutated, "independent state transition")
                prev = sha_val
                if ok == 0:
                    failed = True
                    require(idx == len(trace["direct"]) - 1, "independent fail-fast violation")
                    break
                if mutated == 1:
                    leaked += 1
            if not failed:
                require(len(trace["direct"]) == len(plan["steps"]), "independent step count")
            committed, g_leaked, g_sha = trace["guarded"]
            require(g_leaked == 0, "independent guarded leak")
            if failed:
                require(committed == 0 and g_sha == trace["init"], "independent rollback mismatch")
            else:
                require(committed == len(plan["steps"]) and g_sha == prev, "independent commit mismatch")
            return leaked

        check_trace(base, "original")
        seq_leaked = check_trace(changed, "edited")
        n = len(changed["steps"])
        effect = Fraction(seq_leaked, n)
        require(row["metrics"] == {
            "guarded_preserved": n,
            "sequential_preserved": n - seq_leaked,
            "sequential_leaked": seq_leaked,
            "edited_steps": n,
            "delta": str(effect),
        }, "independent metric mismatch")
        differences.append(effect)
    fixture = differences.pop()
    n = len(differences)
    low = (sum(differences) - max(differences)) / (n - 1)
    high = (sum(differences) - min(differences)) / (n - 1)
    decision = "accepted" if low > 0 else "rejected" if high <= 0 else "inconclusive"
    require(finding["verdict"] == decision and finding["mean_delta"] == str(mean(differences))
            and finding["leave_one_out_range"] == [str(low), str(high)]
            and finding["fixture_delta"] == str(fixture), "independent decision mismatch")
    return {
        "arithmetic": "verified",
        "shared_dependency": "producer-mcp mock backend traces",
        "external_review": "pending",
        "holdout_agrees_with_panel": (fixture > 0) == (mean(differences) > 0),
    }
