/// A reported architecture comparison across two variants.
scenario "an architecture study" -> Receipt {
    let p = root Project
    let r = p.verifications.insert(
        Receipt(
            digest: "9999888877776666555544443333222299998888777766665555444433332222",
            source: "",
            evidence: "architecture_study",
            status: .passed,
            study: true,
            study_stage: .aggregate,
            study_original_receipt_sha256: "5555555555555555555555555555555555555555555555555555555555555555",
            study_producer_sha256: "6666666666666666666666666666666666666666666666666666666666666666",
            study_input_identity_sha256: "7777777777777777777777777777777777777777777777777777777777777777",
            study_expected_comparison_words: 2048,
            compiler_flags: [],
            excludes: [
                "full_model_execution",
                "coding_quality",
                "physical_ppa",
                "manufacturing",
                "payload_authentication",
                "synthesized_netlist_equivalence",
            ],
        ),
    )
    r.checks.insert(Check(name: "input_identity_recorded", result: .passed))
    r.checks.insert(Check(name: "all_variants_complete_outputs", result: .passed))
    r.checks.insert(Check(name: "protocol_controls", result: .passed))
    r.checks.insert(Check(name: "wrong_coefficient_rejected", result: .passed))
    r.checks.insert(Check(name: "wrong_row_rejected", result: .passed))
    r.checks.insert(Check(name: "generic_structure_observed", result: .passed))
    r.checks.insert(Check(name: "linked_stages_match_inputs", result: .passed))
    r.tools.insert(
        Tool(
            name: "window",
            version: "prepared",
            executable_sha256: "8888888888888888888888888888888888888888888888888888888888888888",
        ),
    )
    r.links.insert(
        StageLink(
            name: "prepare",
            receipt_sha256: "9999999999999999999999999999999999999999999999999999999999999999",
            producer_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            input_identity_sha256: "7777777777777777777777777777777777777777777777777777777777777777",
        ),
    )
    r.links.insert(
        StageLink(
            name: "numerical",
            receipt_sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            producer_sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            input_identity_sha256: "7777777777777777777777777777777777777777777777777777777777777777",
        ),
    )
    let fast = r.variants.insert(
        Variant(
            identity: "packed-4bit",
            numerical: true,
            cold_program_cycles: 5120,
            vector_load_cycles: 4096,
            warm_cycles: 2048,
            accepted_weight_bytes: 524288,
            accepted_descriptor_bytes: 8192,
            cache_reads: 1024,
            quantizer_packets: 64,
            comparison_words: 2048,
            output_sha256: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            synthesis: true,
            generic_logic_cells: 9940,
            activation_cache_bits: 65536,
            programmed_weight_bits: 4194304,
            fixed_initialized_bits: 1024,
        ),
    )
    fast.memories.insert(
        Memory(
            name: "weights",
            width_bits: 64,
            depth_words: 8192,
            bits: 524288,
            read_ports: 1,
            clocked_read_ports: 1,
            write_ports: 1,
            fully_initialized: true,
        ),
    )
    r.variants.insert(
        Variant(
            identity: "fp32",
            numerical: true,
            cold_program_cycles: 2048,
            vector_load_cycles: 4096,
            warm_cycles: 2048,
            accepted_weight_bytes: 4194304,
            accepted_descriptor_bytes: 8192,
            cache_reads: 1024,
            quantizer_packets: 0,
            comparison_words: 2048,
            output_sha256: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            synthesis: true,
            generic_logic_cells: 12040,
            activation_cache_bits: 65536,
            programmed_weight_bits: 33554432,
            fixed_initialized_bits: 1024,
        ),
    )
    r
}
