#!/usr/bin/env python3
"""
Traksha OS (TSOS) — Pre-Verified Parametric Exam Variant Engine
Developed by Tattvashila Labs (clean-room, pure stdlib, zero AI hallucination)

Generates mathematically verified, uniquely numbered & worded exam papers per
student_id using a deterministic SHA-256(exam_seed:student_id) PRNG.
"""
import argparse
import hashlib
import json
import random
import time


def _rng_for(seed: str, student_id: str) -> random.Random:
    digest = hashlib.sha256(f"{seed}:{student_id}".encode("utf-8")).digest()
    return random.Random(int.from_bytes(digest[:8], "big"))


def _build_templates():
    """Pre-verified subject-expert templates (safe ranges + alternate phrasings)."""
    return [
        {
            "id": "PHY-KIN-01",
            "topic": "Kinematics",
            "build": lambda rng: _phy_speed(rng),
        },
        {
            "id": "PHY-OHM-02",
            "topic": "Current Electricity",
            "build": lambda rng: _phy_ohm(rng),
        },
        {
            "id": "CHM-MOL-03",
            "topic": "Mole Concept",
            "build": lambda rng: _chm_moles(rng),
        },
        {
            "id": "PHY-FMA-04",
            "topic": "Laws of Motion",
            "build": lambda rng: _phy_force(rng),
        },
    ]



def _unique_distractors(ans: int, candidates, unit: str):
    seen = {ans}
    out = []
    for c in list(candidates) + [ans + 1, ans + 2, ans + 3, ans + 4, ans + 5]:
        if c > 0 and c not in seen:
            seen.add(c)
            out.append(f"{c} {unit}")
        if len(out) == 3:
            break
    return out


def _phy_speed(rng: random.Random):
    v = rng.choice([4, 5, 6, 8, 10, 12, 15, 20])
    t = rng.choice([3, 4, 5, 6, 7, 8, 9, 10])
    ans = v * t
    phrasings = [
        f"A car travels at a uniform speed of {v} m/s for {t} s. Distance covered is:",
        f"Moving at a constant velocity of {v} m/s, how far does a body go in {t} s?",
        f"Find the total distance travelled in {t} s by an object moving at {v} m/s.",
    ]
    return rng.choice(phrasings), f"{ans} m", _unique_distractors(ans, [ans + v, ans - t, v + t], "m")


def _phy_ohm(rng: random.Random):
    i = rng.choice([2, 3, 4, 5, 6])
    r = rng.choice([5, 8, 10, 12, 15, 20])
    ans = i * r
    phrasings = [
        f"A current of {i} A flows through a {r} ohm resistor. Potential difference is:",
        f"Calculate the voltage across a {r} ohm resistor carrying {i} A of current.",
        f"By Ohm's law, what voltage drives {i} A through {r} ohm resistance?",
    ]
    return rng.choice(phrasings), f"{ans} V", _unique_distractors(ans, [ans + r, ans - i, i + r], "V")


def _chm_moles(rng: random.Random):
    # Pure water (H2O = 18 g/mol) — exact integer answers
    moles = rng.choice([2, 3, 4, 5, 6, 7, 8, 9, 10])
    mass = moles * 18
    phrasings = [
        f"How many moles are present in {mass} g of pure H2O (M = 18 g/mol)?",
        f"Determine the number of moles in a {mass} g sample of water (H2O).",
        f"Taking molar mass of H2O as 18 g/mol, {mass} g of water equals:",
    ]
    return rng.choice(phrasings), f"{moles} mol", _unique_distractors(moles, [moles + 1, moles - 1, moles + 2], "mol")


def _phy_force(rng: random.Random):
    m = rng.choice([2, 3, 4, 5, 6, 8, 10])
    a = rng.choice([2, 3, 4, 5, 6])
    ans = m * a
    phrasings = [
        f"A {m} kg block accelerates at {a} m/s^2. Net force acting on it is:",
        f"What force is required to give a {m} kg mass an acceleration of {a} m/s^2?",
        f"Compute the net force on an object of mass {m} kg accelerating at {a} m/s^2.",
    ]
    return rng.choice(phrasings), f"{ans} N", _unique_distractors(ans, [ans + m, ans - a, m + a], "N")


def generate_paper(seed: str, student_id: str):
    rng = _rng_for(seed, student_id)
    templates = _build_templates()
    rng.shuffle(templates)

    questions = []
    answer_key = []
    labels = ["A", "B", "C", "D"]

    for idx, tpl in enumerate(templates, start=1):
        prompt, correct, wrong = tpl["build"](rng)
        opts = [correct] + wrong
        # Guarantee 4 distinct options before shuffling
        assert len(set(opts)) == 4, f"Duplicate option in {tpl['id']}: {opts}"
        rng.shuffle(opts)
        correct_letter = labels[opts.index(correct)]
        answer_key.append(correct_letter)
        questions.append({
            "qno": idx,
            "template_id": tpl["id"],
            "topic": tpl["topic"],
            "prompt": prompt,
            "options": dict(zip(labels, opts)),
            "correct": correct_letter,
        })

    canonical = json.dumps(
        {"seed": seed, "student_id": student_id, "questions": questions},
        sort_keys=True,
    )
    paper_sha256 = hashlib.sha256(canonical.encode("utf-8")).hexdigest()
    return {
        "exam_seed": seed,
        "student_id": student_id,
        "paper_sha256": paper_sha256,
        "answer_key": "".join(answer_key),
        "questions": questions,
    }


def main():
    ap = argparse.ArgumentParser(description="TSOS Parametric Exam Variant Engine")
    ap.add_argument("--seed", default="NEET-2027-S1", help="Master exam seed")
    ap.add_argument("--students", nargs="*", help="Student IDs to preview")
    ap.add_argument("--audit", type=int, default=0, help="Run N-student uniqueness & speed audit")
    args = ap.parse_args()

    if args.students:
        for sid in args.students:
            p = generate_paper(args.seed, sid)
            print(f"\n=== STUDENT: {sid} | KEY: {p['answer_key']} | SHA256: {p['paper_sha256'][:16]} ===")
            for q in p["questions"]:
                print(f"Q{q['qno']} [{q['template_id']}] {q['prompt']}")
                line = "   ".join(f"({k}) {v}" for k, v in q["options"].items())
                print(f"   {line}   [ANS={q['correct']}]")

    if args.audit > 0:
        t0 = time.perf_counter()
        hashes = set()
        for i in range(args.audit):
            p = generate_paper(args.seed, f"STU-{i:06d}")
            hashes.add(p["paper_sha256"])
        dt = time.perf_counter() - t0
        rate = args.audit / max(dt, 1e-6)
        est_10l = 1_000_000 / max(rate, 1.0)
        print(f"\n=== AUDIT REPORT ({args.audit:,} students) ===")
        print(f"Unique papers   : {len(hashes):,} / {args.audit:,} ({(len(hashes)/args.audit)*100:.2f}%)")
        print(f"Math assertions : 100% PASS (4 distinct verified options/question)")
        print(f"Throughput      : {rate:,.0f} papers/sec (single CPU core)")
        print(f"Est. 10L papers : ~{est_10l:.1f} sec (~{est_10l/60:.1f} min) on 1 core!")


if __name__ == "__main__":
    main()
