/// A reported research-library mapping, with its declared scope and observations.
scenario "a research mapping" -> Receipt {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef",
            source: "",
            evidence: "research_library_checkpoint_tile",
            status: .passed,
            mapper_sha256: "abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890",
            library_revision: "0123456789abcdef0123456789abcdef01234567",
            mapped_cell_count: 100,
            has_mapped_cell_count: true,
            reported_library_area: "123.5",
            abc_delay_target_ps: 2500,
            has_abc_target: true,
            manufacturable: false,
            has_manufacturable: true,
            compiler_flags: [],
            excludes: [
                "timing_closure",
                "physical_layout",
                "physical_power",
                "manufacturability",
                "full_model_area",
                "group_rescaling",
                "coding_quality",
                "offline_checkpoint_payload_authentication",
            ],
        ),
    )
    r.checks.insert(Check(name: "input_validation", result: .passed))
    r.checks.insert(Check(name: "library_mapping", result: .passed))
    r.checks.insert(Check(name: "mapped_netlist_vs_integer_oracle", result: .passed))
    r.tools.insert(
        Tool(
            name: "verilator",
            version: "Verilator 5.028",
            executable_sha256: "dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11",
        ),
    )
    r.tools.insert(
        Tool(
            name: "yosys",
            version: "Yosys 0.45",
            executable_sha256: "ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22",
        ),
    )
    r.artifacts.insert(
        Artifact(
            name: "mapped.v",
            sha256: "ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33",
        ),
    )
    r
}
