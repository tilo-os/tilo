/// A reported CPU operator receipt: its numerical observations, one by one.
scenario "a cpu operator receipt" {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "0b1c2d3e4f5061728394a5b6c7d8e9f00b1c2d3e4f5061728394a5b6c7d8e9f0",
            source: "",
            evidence: "cpu_rms_norm_operator",
            status: .passed,
            operator: true,
            compiler_flags: [],
            excludes: [],
        ),
    )
    r.observations.insert(
        Observation(
            label: "RMS normalization of a 4x8 f32 input",
            kind: .rms_norm,
            cycles: 1200,
            accepted_inputs: 32,
            accepted_outputs: 32,
        ),
    )
    p
}
