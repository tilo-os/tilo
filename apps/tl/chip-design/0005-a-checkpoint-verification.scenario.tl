/// An imported checkpoint verification receipt, with the checks and identities it reports.
scenario "a checkpoint verification" -> Receipt {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "5d41402abc4b2a76b9719d911017c5925d41402abc4b2a76b9719d911017c592",
            source: "",
            evidence: "checkpoint_tile_integer_contract",
            status: .passed,
            imported_bytes_sha256: "",
            declared_toolchain_image: "sha256:0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0",
            sample_manifest_sha256: "aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44",
            verifier_sha256: "bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55",
            artifact_validator_sha256: "cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66",
            synthetic_activations: true,
            has_synthetic_activations: true,
            compiler_flags: [],
            excludes: [
                "full_checkpoint_integrity",
                "group_rescaling",
                "activation_quantization",
                "full_model_execution",
                "coding_quality",
                "physical_ppa",
            ],
        ),
    )
    r.checks.insert(Check(name: "generic_synthesis", result: .passed))
    r.checks.insert(Check(name: "netlist_vs_integer_oracle", result: .passed))
    r.checks.insert(Check(name: "rtl_vs_integer_oracle", result: .passed))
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
            name: "synthesized.v",
            sha256: "ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33",
        ),
    )
    r
}
