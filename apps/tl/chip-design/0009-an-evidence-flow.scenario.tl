/// A reported evidence flow with a placed physical stage.
scenario "an evidence flow" -> Macro {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "0f0e0d0c0b0a090807060504030201000f0e0d0c0b0a09080706050403020100",
            source: "",
            evidence: "evidence_flow",
            status: .passed,
            imported_bytes_sha256: "1111222233334444555566667777888899990000aaaabbbbccccddddeeeeffff",
            flow: true,
            flow_title: "A reported integer tile flow",
            flow_input_identity_sha256: "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999",
            compiler_flags: [],
            excludes: [
                "artifact_authentication",
                "silicon_measurement",
                "manufacturing",
                "model_quality",
            ],
        ),
    )
    r.tools.insert(
        Tool(
            name: "verilator",
            version: "Verilator 5.028",
            executable_sha256: "dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11",
        ),
    )
    let cpu = r.stages.insert(
        Stage(
            key: "cpu",
            title: "CPU reference",
            status: .passed,
            original_receipt_artifact: "cpu.json",
            producer_sha256: "1111111111111111111111111111111111111111111111111111111111111111",
            input_identity_sha256: "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999",
            limitations: ["Reported only; no signoff."],
        ),
    )
    cpu.observed = .cpu_reference
    cpu.observation = "2048 words compared, 0 differing"
    cpu.facts = Observation(
        label: "CPU reference",
        kind: .cpu_reference,
        compared_words: 2048,
        differing_words: 0,
        output_sha256: "abababababababababababababababababababababababababababababababab",
    )
    let rtl = r.stages.insert(
        Stage(
            key: "rtl",
            title: "RTL simulation",
            status: .passed,
            original_receipt_artifact: "rtl.json",
            producer_sha256: "2222222222222222222222222222222222222222222222222222222222222222",
            input_identity_sha256: "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999",
            limitations: ["Reported only; no signoff."],
        ),
    )
    rtl.observed = .rtl_simulation
    rtl.observation = "64 accepted inputs, 64 outputs, 8192 cycles"
    rtl.facts = Observation(
        label: "RTL simulation",
        kind: .rtl_simulation,
        outcome: .completed,
        cycles: 8192,
        accepted_inputs: 64,
        accepted_outputs: 64,
        output_sha256: "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
    )
    let synth = r.stages.insert(
        Stage(
            key: "synth",
            title: "Generic synthesis",
            status: .passed,
            original_receipt_artifact: "synth.json",
            producer_sha256: "3333333333333333333333333333333333333333333333333333333333333333",
            input_identity_sha256: "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999",
            limitations: ["Reported only; no signoff."],
        ),
    )
    synth.observed = .generic_synthesis
    synth.observation = "9940 logic cells, 0 logical memory bits"
    synth.facts = Observation(
        label: "Generic synthesis",
        kind: .generic_synthesis,
        logic_cells: 9940,
        logical_memory_bits: 0,
    )
    let physical = r.stages.insert(
        Stage(
            key: "physical",
            title: "Extracted library estimate",
            status: .passed,
            original_receipt_artifact: "physical.json",
            producer_sha256: "4444444444444444444444444444444444444444444444444444444444444444",
            input_identity_sha256: "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999",
            limitations: ["Placement footprints only; no layout authentication."],
        ),
    )
    physical.observed = .library_physical
    physical.observation = "research-library: 1840 routed nets, 0 router violations"
    physical.facts = Observation(
        label: "Extracted library estimate",
        kind: .library_physical,
        library: "research-library",
        clock_constraint_ns: "4",
        setup_slack_ns: "0.12",
        hold_slack_ns: "0.04",
        routed_signal_nets: 1840,
        router_violations: 0,
        library_area_um2: "4820.25",
    )
    physical.placed = true
    physical.database_artifact = "db.h5"
    physical.observation_artifact = "report.json"
    physical.dbu_per_micron = 1000
    physical.die_left = 0
    physical.die_bottom = 0
    physical.die_right = 100000
    physical.die_top = 80000
    physical.total_instances = 1842
    physical.omitted_instances = 1838
    let sram = physical.macros.insert(
        Macro(
            slot: "sram-0",
            name: "SRAM0",
            master: "sram_1rw",
            orientation: .r0,
            placement: "placed",
            left: 8000,
            bottom: 12000,
            right: 26000,
            top: 32000,
        ),
    )
    physical.macros.insert(
        Macro(
            slot: "sram-1",
            name: "SRAM1",
            master: "sram_1rw",
            orientation: .mx,
            placement: "locked",
            left: 62000,
            bottom: 40000,
            right: 80000,
            top: 62000,
        ),
    )
    r.dependencies.insert(
        Dependency(from: "cpu", to: "rtl", kind: .verification, artifact: "rtl.json"),
    )
    r.dependencies.insert(
        Dependency(from: "rtl", to: "synth", kind: .build, artifact: "synth.json"),
    )
    r.dependencies.insert(
        Dependency(from: "synth", to: "physical", kind: .verification, artifact: "physical.json"),
    )
    r.subflows.insert(
        Subflow(key: "layer-group", title: "Additional layer group", summary_artifact: "next.json"),
    )
    r.artifacts.insert(
        Artifact(
            name: "cpu.json",
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
    )
    r.artifacts.insert(
        Artifact(
            name: "rtl.json",
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ),
    )
    r.artifacts.insert(
        Artifact(
            name: "synth.json",
            sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        ),
    )
    r.artifacts.insert(
        Artifact(
            name: "physical.json",
            sha256: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        ),
    )
    r.artifacts.insert(
        Artifact(
            name: "next.json",
            sha256: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        ),
    )
    sram
}
