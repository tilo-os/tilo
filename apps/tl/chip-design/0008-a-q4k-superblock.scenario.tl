/// A reported Q4_K superblock receipt, with the generic cells it observed.
scenario "a q4k superblock" -> Receipt {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "fedcba0987654321fedcba0987654321fedcba0987654321fedcba0987654321",
            source: "",
            evidence: "q4k_superblock_residue_rtl",
            status: .passed,
            declared_toolchain_image: "sha256:0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0",
            sample_sha256: "aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44",
            sample_receipt_sha256: "bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55",
            rtl_source_sha256: "cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66aa11bb22cc33dd44ee55ff66",
            real_protocol: "SUPERBLOCK_PASS groups=8 inputs=2048 stalls=7 overlap=7",
            c_instrumentation: "write aux32[8] and sumi immediately before original FP32 scaling; no numerical changes",
            compiler_flags: [
                "-std=c11",
                "-O0",
                "-fno-fast-math",
                "-ffp-contract=off",
                "oracle.c",
                "-lm",
                "-o",
                "oracle",
            ],
            external_scalar_comparisons: 32,
            has_external_scalar_comparisons: true,
            generic_cell_count: 9940,
            has_generic_cell_count: true,
            excluded_metadata_cells: 12,
            has_excluded_metadata_cells: true,
            excludes: [
                "FP32_rescaler_RTL",
                "actual_activation_capture",
                "optimized_backend_equivalence",
                "complete_layer",
                "BF16_conversion_lineage",
                "model_quality",
                "PPA",
                "manufacturability",
            ],
        ),
    )
    for name in [
        "immutable_real_superblocks",
        "pinned_primary_source",
        "real_integer_banks_protocol_exact_and_primary_C",
        "full_A8_extremes_and_lane_endpoints",
        "fault_sign_rejected",
        "fault_scale_rejected",
        "fault_minimum_rejected",
        "generic_synthesis_and_check",
    ] {
        r.checks.insert(Check(name: name, result: .passed))
    }
    r.tools.insert(
        Tool(
            name: "gcc",
            version: "gcc 14.2.1",
            executable_sha256: "1f28c67c201081aaf051bdf1efdfa559f98b4ec4ddcb6f6f236ac5cd6c1f7db6",
        ),
    )
    r.generic_cells.insert(CellCount(name: "$_ANDNOT_", count: 2367))
    r.generic_cells.insert(CellCount(name: "$_XOR_", count: 4312))
    r.generic_cells.insert(CellCount(name: "$_MUX_", count: 3261))
    r
}
