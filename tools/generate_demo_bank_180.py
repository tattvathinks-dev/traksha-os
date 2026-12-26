#!/usr/bin/env python3
"""Generate an original, copyright-free 180-question NEET-format master pool (45P + 45C + 90B)."""
import json, pathlib

OUT = pathlib.Path("tools/sample_exam_bank_180.json")

# Subject counts matching standard 180Q structure
subjects = (
    [("Physics", i) for i in range(1, 46)]
    + [("Chemistry", i) for i in range(1, 46)]
    + [("Biology", i) for i in range(1, 91)]
)

questions = []
for idx, (subj, num) in enumerate(subjects, start=1):
    arch = (num - 1) % 4
    if subj == "Physics":
        a = 2 + (num % 9)
        b = 3 + ((num * 2) % 7)
        if arch == 0:
            ans = a * b
            q_text = f"[PHY-{num:02d}] A body moves with uniform velocity {a} m/s for {b} s. Distance covered is:"
            opts = [f"{ans} m", f"{ans + a} m", f"{ans - 1} m", f"{a + b} m"]
            shuffle = True
        elif arch == 1:
            q_text = f"[PHY-{num:02d}] Statement I: SI unit of force is newton. Statement II: 1 N = 1 kg·m/s^2 (Ref #{num})."
            opts = [
                "Both Statement I and Statement II are correct",
                "Both Statement I and Statement II are incorrect",
                "Statement I is correct but Statement II is incorrect",
                "Statement I is incorrect but Statement II is correct",
            ]
            shuffle = False
        elif arch == 2:
            q_text = f"[PHY-{num:02d}] Assertion (A): Work done by friction on a moving block is negative. Reason (R): Friction opposes relative motion (Set #{num})."
            opts = [
                "Both (A) and (R) are true and (R) explains (A)",
                "Both (A) and (R) are true but (R) does not explain (A)",
                "(A) is true but (R) is false",
                "(A) is false but (R) is true",
            ]
            shuffle = False
        else:
            q_text = f"[PHY-{num:02d}] Match List-I (Quantity) with List-II (SI Unit) [Ref #{num}]: Force->N, Power->W, Charge->C, Energy->J."
            opts = [
                "Force-N, Power-W, Charge-C, Energy-J",
                "Force-J, Power-W, Charge-C, Energy-N",
                "Force-N, Power-C, Charge-W, Energy-J",
                "Force-W, Power-N, Charge-J, Energy-C",
            ]
            shuffle = True
    elif subj == "Chemistry":
        z = 6 + (num % 20)
        if arch == 0:
            q_text = f"[CHM-{num:02d}] At constant temperature, if pressure doubles on an ideal gas sample (#{num}), its volume becomes:"
            opts = ["Half (V/2)", "Double (2V)", "Four times (4V)", "Unchanged (V)"]
            shuffle = True
        elif arch == 1:
            q_text = f"[CHM-{num:02d}] Statement I: pH of pure water at 298 K is 7. Statement II: Neutral solutions have [H+] = [OH-] (Ref #{num})."
            opts = [
                "Both Statement I and Statement II are correct",
                "Both Statement I and Statement II are incorrect",
                "Statement I is correct but Statement II is incorrect",
                "Statement I is incorrect but Statement II is correct",
            ]
            shuffle = False
        elif arch == 2:
            q_text = f"[CHM-{num:02d}] Assertion (A): Atomic radius decreases across a period. Reason (R): Effective nuclear charge increases (Z={z})."
            opts = [
                "Both (A) and (R) are true and (R) explains (A)",
                "Both (A) and (R) are true but (R) does not explain (A)",
                "(A) is true but (R) is false",
                "(A) is false but (R) is true",
            ]
            shuffle = False
        else:
            q_text = f"[CHM-{num:02d}] Match Bond Type [Ref #{num}]: NaCl->Ionic, CH4->Covalent, Cu->Metallic, H2O..H2O->Hydrogen."
            opts = [
                "NaCl-Ionic, CH4-Covalent, Cu-Metallic, H2O-Hydrogen",
                "NaCl-Covalent, CH4-Ionic, Cu-Metallic, H2O-Hydrogen",
                "NaCl-Ionic, CH4-Metallic, Cu-Covalent, H2O-Hydrogen",
                "NaCl-Hydrogen, CH4-Covalent, Cu-Ionic, H2O-Metallic",
            ]
            shuffle = True
    else:
        if arch == 0:
            q_text = f"[BIO-{num:02d}] Which organelle is primarily responsible for ATP synthesis via oxidative phosphorylation (Ref #{num})?"
            opts = ["Mitochondria", "Ribosome", "Lysosome", "Golgi apparatus"]
            shuffle = True
        elif arch == 1:
            q_text = f"[BIO-{num:02d}] Statement I: DNA replication is semi-conservative. Statement II: Each daughter helix retains one parental strand (Ref #{num})."
            opts = [
                "Both Statement I and Statement II are correct",
                "Both Statement I and Statement II are incorrect",
                "Statement I is correct but Statement II is incorrect",
                "Statement I is incorrect but Statement II is correct",
            ]
            shuffle = False
        elif arch == 2:
            q_text = f"[BIO-{num:02d}] Assertion (A): Xylem transports water upward. Reason (R): Transpirational pull creates negative pressure (Ref #{num})."
            opts = [
                "Both (A) and (R) are true and (R) explains (A)",
                "Both (A) and (R) are true but (R) does not explain (A)",
                "(A) is true but (R) is false",
                "(A) is false but (R) is true",
            ]
            shuffle = False
        else:
            q_text = f"[BIO-{num:02d}] Match Tissue [Ref #{num}]: Xylem->Water, Phloem->Food, RBC->O2 transport, Neuron->Impulse."
            opts = [
                "Xylem-Water, Phloem-Food, RBC-O2, Neuron-Impulse",
                "Xylem-Food, Phloem-Water, RBC-O2, Neuron-Impulse",
                "Xylem-Water, Phloem-O2, RBC-Food, Neuron-Impulse",
                "Xylem-Impulse, Phloem-Food, RBC-O2, Neuron-Water",
            ]
            shuffle = True

    questions.append({
        "id": f"Q{idx:03d}",
        "subject": subj,
        "archetype": ["direct_mcq", "statement_i_ii", "assertion_reason", "match_list"][arch],
        "prompt": q_text,
        "options": opts,
        "correct": 0,
        "shuffle_options": shuffle,
        "marking": {"correct": 4, "wrong": -1, "unattempted": 0},
    })

bank = {
    "exam_id": "TSOS-SCHOOL-PILOT-180",
    "title": "Original 180Q Pilot Mock (45P + 45C + 90B)",
    "duration_minutes": 180,
    "questions": questions,
}
OUT.write_text(json.dumps(bank, indent=2), encoding="utf-8")
print(f"Generated {len(questions)} original questions -> {OUT} ({OUT.stat().st_size} bytes)")
